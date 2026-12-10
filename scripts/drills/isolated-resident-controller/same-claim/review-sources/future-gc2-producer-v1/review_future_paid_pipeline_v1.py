#!/usr/bin/env python3
"""Offline function-graph review of both future/GC2 paid-controller successors.

The exact source functions run through scope authentication, paid context setup,
four-peer observation, producer coverage, typed funding/group gates, one-edge
receipts, actual inclusion, proof tails and historical continuation. The saved
native Common-TB1 proof/61 fee records and native source bytes are real. Paid
packet groups, the optional installed-GC2 graph, and subsequent selected blocks
are explicitly synthetic transport fixtures, never native admission evidence.
Only file, kernel/runtime observation, RPC and the single child-process transport
are replayed. No verifier, scope decision, wire decoder or acceptance checker is
replaced with a success stub. Native/process/network APIs remain globally denied.
"""
from __future__ import annotations
import argparse, ast, contextlib, copy, ctypes, hashlib, importlib.machinery, importlib.util
import io, json, os, socket, struct, subprocess, sys, tempfile, types
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

B=Path(__file__).resolve().parent
G=B.parent
ROOT=B.parents[1]
PT=G/'producer_template_01'
CL=G/'read_retry_future_01/capacity_lineage_01'
FIX=B/'saved_scope_fixture_01'
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=E.parent/'mac-devnet-short-court-rolling-three'
V=F/'variable-clock'
RESULTS=[]
FORBIDDEN=[]

def raw(v):return (json.dumps(v,sort_keys=True,indent=2)+'\n').encode()
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def check(v,msg):
 if not v:raise AssertionError(msg)
def case(name,f,error=None):
 caught=None
 try:f();good=error is None
 except BaseException as exc:caught=repr(exc);good=error is not None and error in str(exc)
 value={'name':name,'status':'PASS' if good else 'FAIL','error':caught,'expectedError':error}
 RESULTS.append(value);print(json.dumps(value),flush=True)
def denied(*a,**k):
 FORBIDDEN.append(repr(a)[:200]);raise AssertionError('external native/process/network API denied')
def load_module(path,name):
 spec=importlib.util.spec_from_file_location(name,path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m


class Files:
 """Exact-hash immutable public file and source-loader transport."""
 def __init__(self):self.files={};self.dirs=set();self.git={}
 def add(self,path,value=None,data=None,replace=False):
  path=Path(path);data=raw(value) if data is None else data
  check(replace or path not in self.files,'duplicate fixture file '+str(path))
  self.files[path]=data;self.dirs.update(path.parents)
  return self.ref(path)
 def ref(self,path):
  path=Path(path);return {'path':str(path),'sha256':hashlib.sha256(self.files[path]).hexdigest()}
 def value(self,path):return json.loads(self.files[Path(path)])
 def install(self,stack):
  original={n:getattr(Path,n) for n in ('read_bytes','read_text','open','is_file','is_dir','is_symlink','resolve','stat','exists')}
  def read(p):return self.files[p] if p in self.files else original['read_bytes'](p)
  def text(p,*a,**k):return self.files[p].decode(k.get('encoding') or 'utf-8') if p in self.files else original['read_text'](p,*a,**k)
  def opened(p,mode='r',*a,**k):
   if p not in self.files:return original['open'](p,mode,*a,**k)
   check(mode in ('r','rb'),'immutable transport file write refused')
   return io.BytesIO(self.files[p]) if 'b' in mode else io.StringIO(self.files[p].decode(k.get('encoding') or 'utf-8'))
  def resolve(p,*a,**k):return p if p in self.files or p in self.dirs else original['resolve'](p,*a,**k)
  def stat(p,*a,**k):
   if p in self.files:return SimpleNamespace(st_size=len(self.files[p]),st_mtime=1.0,st_mode=0o100600)
   return original['stat'](p,*a,**k)
  methods={'read_bytes':read,'read_text':text,'open':opened,'resolve':resolve,'stat':stat,
   'is_file':lambda p:p in self.files or original['is_file'](p),
   'is_dir':lambda p:p in self.dirs or original['is_dir'](p),
   'exists':lambda p:p in self.files or p in self.dirs or original['exists'](p),
   'is_symlink':lambda p:False if p in self.files or p in self.dirs else original['is_symlink'](p)}
  for n,fn in methods.items():stack.enter_context(patch.object(Path,n,fn))
  loader=importlib.machinery.SourceFileLoader.get_data
  stack.enter_context(patch.object(importlib.machinery.SourceFileLoader,'get_data',
   lambda obj,path:self.files[Path(path)] if Path(path) in self.files else loader(obj,path)))
 def native_git(self,argv,**kw):
  if len(argv)==5 and argv[:2]==['git','-C'] and argv[3]=='show':key=(argv[2],argv[4])
  elif len(argv)==3 and argv[:2]==['git','show']:key=(str(kw['cwd']),argv[2])
  else:return denied(argv,kw)
  check(key in self.git,'unretained Git source read '+str(key));return self.git[key]


def install_sources(fs):
 for r in json.loads((FIX/'SAVED_PUBLIC_SOURCE_MANIFEST.json').read_bytes()):
  data=(FIX/r['saved']).read_bytes();check(hashlib.sha256(data).hexdigest()==r['sha256'],'saved source changed')
  fs.add(r['path'],data=data)
 for path in list(B.glob('*.py')):
  if path.name.startswith(('advance_','prepare_','native_')):fs.add(E/path.name,data=path.read_bytes())
 for path in CL.glob('*.py'):
  if E/path.name not in fs.files:fs.add(E/path.name,data=path.read_bytes())
 extras={E/'native_worker_wire.py':G/'native_worker_wire.py',
  E/'native_worker_packets_future_v1.py':G/'future_eligibility_audit_01/native_worker_packets_future_v1.py',
  E/'native_paid_stage_packets_v2.py':ROOT/'downstream_p2_audit_01/source/native_paid_stage_packets_v2.py',
  E/'same_claim_orchestrator_v3.py':ROOT/'downstream_p2_audit_01/source/same_claim_orchestrator_v3.py',
  E/'pace_to_native_read_retry_v2.py':G/'read_retry_future_01/pace_to_native_read_retry_v2.py',
  F/'pace_to.py':G/'fee_recovery_01/pace_to.py',
  E.parent/'mac-devnet-2b67d21d6/scripts/drills/misaka_wrpc_json.py':G/'fee_recovery_01/misaka_wrpc_json.py',
  E/'advance_held5565_owner_recovery_locks_v6.py':PT/'advance_held5565_owner_recovery_locks_v6.py',
  E/'native_stack_runtime_v2.py':PT/'native_stack_runtime_v2.py'}
 for dest,source in extras.items():
  if dest not in fs.files:fs.add(dest,data=source.read_bytes())
 for r in json.loads((FIX/'paid_native/SOURCE_REFERENCES.json').read_bytes()):
  data=(FIX/'paid_native'/r['saved']).read_bytes();check(hashlib.sha256(data).hexdigest()==r['sha256'],'native saved blob changed')
  fs.git[(r['source'],r['commit']+':'+r['path'])]=data
 fs.git[(str(E.parent/'rdc-integration-20261209'),'a614342e3e1f9f6b894407ab6ae8c76de5f4040a:kaspad/src/palw_heartbeat_miner.rs')]=(PT/'palw_heartbeat_miner.rs').read_bytes()


def profile_and_process(fs,policy,base_observed):
 profile_path=G/'future_eligibility_audit_01/profile_binding_sources_01/isolated-p2-blue3710.borsh'
 fs.add(policy.PROFILE,data=profile_path.read_bytes())
 topology=json.loads((PT/'local-nodes.json').read_bytes())
 # The source capture is the earlier additive launcher. Future typed runtimes
 # retain the complete native argv in topology; model that public transport
 # explicitly, without changing a live topology or claiming capacity adoption.
 for expected,actual in zip(topology['node'],base_observed['processes']['nodes'],strict=True):expected['argv']=actual['argv'][1:]
 fs.add(F/'local-nodes.json',topology)
 origin_path=B/'independent-policy-fixtures/origin.json';fs.add(base_observed['origin']['path'],data=origin_path.read_bytes())
 fs.add(V/'clock.json',base_observed['clock'])
 capture=json.loads((G/'fee_recovery_01/checkpoint_shape_v2/after.json').read_bytes())
 for n,row in enumerate(base_observed['nodes']):row['profile']=capture['nodes'][n]['profile']
 return capture['nodes'][0]['profile']


def fixture_gc2_rows(gc2,w,profile):
 tree=ast.parse((G/'review_native_gc2_worker_v2.py').read_text())
 nodes=[n for n in tree.body if isinstance(n,ast.FunctionDef) and n.name in ('hid','fixture')]
 ns={'m':gc2,'w':w,'struct':struct,'hashlib':hashlib,'q':lambda n:struct.pack('<Q',n)}
 text='\n\n'.join(ast.get_source_segment((G/'review_native_gc2_worker_v2.py').read_text(),n) for n in nodes)
 text=text.replace('hid(2)',"bytes.fromhex(profile['genesis'])").replace('hid(15)',"bytes.fromhex(profile['profileId'])")
 text=text.replace('q(1000)+q(900)+q(950)','q(100000)+q(90000)+q(95000)')
 text=text.replace('q(1950)','q(96000)').replace('800 if i<5 else 949','80000 if i<5 else 94999')
 ns['profile']=profile;exec(compile(text,'<explicit-synthetic-GC2-public-rows>','exec'),ns)
 return ns['fixture']()


def add_rows_to_proof(proof,additions):
 result=copy.deepcopy(proof);values={bytes(r['key']):bytes(r['value']) for r in result['rows']}
 for key,value in additions.items():values[bytes([212])+len(key).to_bytes(4,'little')+key]=value
 keys=sorted(values,key=lambda k:(k[0],k[5:]));h=hashlib.blake2b(key=b'misaka-palw/kernel-route/aux-root/v1')
 h.update(len(keys).to_bytes(8,'little'))
 for key in keys:h.update(key);h.update(len(values[key]).to_bytes(4,'little'));h.update(values[key])
 preimage=bytearray(result['statePreimage']);at=preimage.index(b'kernel-route/v1')+len(b'kernel-route/v1')+64
 preimage[at:at+64]=h.digest();root=hashlib.blake2b(preimage,key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
 result['statePreimage']=list(preimage);result['rows']=[{'key':list(k),'value':list(values[k])} for k in keys]
 result['header']['palwStateRoot']=root
 return result,root


class Graph:
 """Synthetic native observations with exact real source/scope/checker functions."""
 def __init__(self,family,tmp,stack):
  self.family=family;self.tmp=tmp;self.stack=stack;self.fs=Files();install_sources(self.fs)
  self.fs.install(stack)
  stack.enter_context(patch.dict(sys.modules,{'misaka_wrpc_json':SimpleNamespace(WsRpc=denied),
   'palw_fleet_pin':SimpleNamespace(observe=denied)}))
  self.w=load_module(E/'native_worker_wire.py','graph_wire_'+family);sys.modules['native_worker_wire']=self.w
  self.reader=load_module(E/'same_claim_orchestrator.py','same_claim_orchestrator');sys.modules['same_claim_orchestrator']=self.reader
  self.k=load_module(E/'native_worker_packets_future_v1.py','graph_packet_'+family)
  self.eligibility=load_module(E/'native_worker_eligibility_future_v2.py','graph_eligibility_'+family)
  self.policy=load_module(E/'native_worker_producer_policy_v1.py','graph_policy_'+family)
  self.gc2=load_module(E/'native_gc2_worker_packets_v2.py','graph_gc2_'+family)
  self.b=load_module(E/'advance_same_claim_current_gc2_v2.py','graph_base_'+family)
  worker='advance_same_claim_workers_future_v6.py' if family=='future' else 'advance_same_claim_workers_gc2_v5.py'
  paid='advance_same_claim_paid_groups_v7.py' if family=='future' else 'advance_same_claim_paid_groups_gc2_v5.py'
  scope='prepare_native_worker_scope_future_v4.py' if family=='future' else 'prepare_native_worker_scope_gc2_v3.py'
  self.g=load_module(E/worker,'graph_worker_'+family);self.paid=load_module(E/paid,'graph_paid_'+family)
  self.scope=load_module(E/scope,'graph_scope_'+family)
  self.q=load_module(E/'native_paid_stage_packets_v2.py','graph_paid_packet_'+family)
  self.o=load_module(E/'native_paid_observer_scope_v7.py','graph_observer_'+family)
  self.runtime=load_module(E/'restart_same_claim_gc2_v2.py','graph_runtime_owner_'+family)
  self.sources={};self.rpc_calls=[];self.process_calls=[];self.edges=[];self.inclusions={};self.permit=None
  self.state=json.loads((PT/'approved-v8-before-projection.json').read_bytes())
  self.profile=profile_and_process(self.fs,self.policy,self.state)
  self.source_scope=self.fs.value(json.loads((PT/'pacing-plan.json').read_bytes())['workerScope']['path'])
  self.actual_source_evidence=self.fs.value(self.source_scope['sourceEvidence']['path'])
  self.proof=self.fs.value(self.source_scope['sourceProof']['path'])
  self.head=copy.deepcopy(self.state['checkpoint']);self.initial_head=copy.deepcopy(self.head)
  self.initial_block=copy.deepcopy(self.state['nodes'][0]['body'])
  self.initial_block=self.rpc_block_from_capture(self.initial_block)
  self.blocks={self.head['block']:self.initial_block}
  self.rows=self.scope.authenticated_rows([self.proof]*4,dict(self.head,parentStateRoot=self.head['palwCommitment']),self.reader)
  self.profile_path=self.fs.ref(self.policy.PROFILE)
  self.candidate=self.fs.value(self.source_scope['candidate']['path'])
  stack.enter_context(patch.object(subprocess,'check_output',self.fs.native_git))
  self.original_public=copy.deepcopy(self.actual_source_evidence['publicCoinsByNode'][0])
  self.protected=copy.deepcopy(self.actual_source_evidence['before']['protected'])
  self.context_ref=self.fs.add(E/f'offline-pipeline-{family}-runtime.json',{'fixture':'typed runtime reader transport only'})
  self.initial_owner=self.fs.add(E/f'offline-pipeline-{family}-initial-owner.json',{'fixture':'retained owner read transport'})
  self.capacity=self.fs.add(E/f'offline-pipeline-{family}-capacity.borsh',data=b'EXPLICIT OFFLINE CAPACITY IDENTITY\n')
  self.c=self.context()
  if family=='gc2':self.install_gc2()
  self.scope_ref=self.make_scope(self.head)
  self.group_spec,self.observer_ref=self.make_paid_group()
  self.plan=self.make_plan(self.scope_ref,self.group_spec,self.observer_ref)
  self.update_templates([list(self.pool),list(reversed(self.pool)),list(self.pool)[1:]+list(self.pool)[:1],list(self.pool)[2:]+list(self.pool)[:2]])
  self.install_transports()

 def rpc_block_from_capture(self,body):
  txs=[dict(copy.deepcopy(v['transaction']),verboseData={'transactionId':v['id']}) for v in body['transactions']]
  return {'header':copy.deepcopy(body['header']),'verboseData':{'isChainBlock':True,'isHeaderOnly':False,'selectedParentHash':body['parent']},'transactions':txs}

 def context(self):
  saved=self.state['processes'];keys=set().union(*(set(r['environment']) for r in saved['nodes']))
  driver=SimpleNamespace(PROTOCOL_ENV=keys-{'PATH','PYTHONPATH','PYTHONDONTWRITEBYTECODE','RUST_MIN_STACK'},
   BASE_ENV={'PATH','PYTHONPATH','PYTHONDONTWRITEBYTECODE'},PROTOCOL_PREFIXES=('MISAKA_','PALW_','KASPA_','DYLD_','LD_'),
   FLEET=F,process_command=lambda pid:None,disk_guard=lambda floor:None)
  graph=self
  class Peer:
   def __init__(self,port,timeout):check(38120<=port<=38123 and timeout==90,'unknown RPC endpoint');self.node=port-38119
   def close(self):pass
   def call(self,method,args=None):return graph.request(self,method,args)
  audit=SimpleNamespace(WsRpc=Peer,request=self.request)
  m=SimpleNamespace(static_inputs=lambda:{'fixture':'static source transport'},absent=lambda p:None,
   save_bytes=lambda path,data:Path(path).write_bytes(data),stop_owned=lambda child,why:0,
   park_permit=lambda directory,label:copy.deepcopy(self.permit))
  owner=SimpleNamespace(process_set=lambda c:copy.deepcopy(saved),protected=lambda c:copy.deepcopy(self.protected),
   preserve=lambda before,after:{},current_context=lambda reference:self.return_context(reference),
   paced_controller=lambda c:{'controller':{'path':str(F/'pace_to.py'),'sha256':'7bcbf65e2f7c2af1b7a4f63e5702e4d29baca7a029f0e6008ce200e197695b12'},'arguments':[]})
  common=SimpleNamespace(snapshot=lambda peer,block,queries:{'observations':{}},inventory=lambda path:{'fixture':'nonce observation only'})
  return {'candidate':self.source_scope['candidate'],'candidateValue':self.candidate,'contextRef':self.context_ref,
   'initialOwnerRecovery':self.initial_owner,'observed':copy.deepcopy(self.state),'held':copy.deepcopy(self.state),
   'protectedTrees':self.protected,'topology':self.fs.ref(F/'local-nodes.json'),'m':m,'x':object(),'common':common,
   'audit':audit,'driver':driver,'runtimeOwner':owner,'switch':SimpleNamespace(HOLD=self.head['block']),
   'recovery':SimpleNamespace(no_controller=lambda:None),'cliBinary':self.candidate['cli'],'installedCapacity':self.capacity}

 def return_context(self,reference):
  check(reference==self.context_ref,'runtime context reference changed')
  return dict(self.c,observed=copy.deepcopy(self.state),held=copy.deepcopy(self.state),protectedTrees=self.protected)

 def install_gc2(self):
  additions,contract,points,key=fixture_gc2_rows(self.gc2,self.w,self.profile)
  self.proof,root=add_rows_to_proof(self.proof,additions)
  self.head['palwCommitment']=root;self.initial_head=copy.deepcopy(self.head)
  for row in self.state['nodes']:
   row['checkpoint']['palwCommitment']=root;row['body']['header']['palwStateRoot']=root
  self.state['checkpoint']=copy.deepcopy(self.head);self.c['observed']=copy.deepcopy(self.state);self.c['held']=copy.deepcopy(self.state)
  self.blocks[self.head['block']]['header']['palwStateRoot']=root
  self.rows=self.scope.authenticated_rows([self.proof]*4,dict(self.head,parentStateRoot=root),self.reader)
  cal=self.source_scope['calendar'];attempt=E/f'offline-pipeline-{self.family}-attempt'
  job=self.fs.add(attempt/'job.json',{'genesis':self.head['genesis'],'assignment':cal['assignment'],'slot':1})
  self.fs.add(attempt/'opening-bounds.json',{'slot':contract['slot']})
  files=[];workers=[]
  for n in (1,3,4):
   v={'version':2,'genesis':self.head['genesis'],'profile':contract['protocolProfile'],'workerActor':f'{60+n:02x}'*64}
   target=F/f'node-{n}/journal/gc2-panel-worker.json';self.fs.add(target,v)
   proposed=self.fs.add(attempt/f'worker-stage/node-{n}-gc2-panel-worker.json',v)
   files.append({'target':str(target),'previous':None,'proposed':proposed});workers.append({'node':n,'actor':v['workerActor']})
   self.protected.setdefault(str(target.parent),{})[target.name]={'bytes':len(self.fs.files[target]),'sha256':self.fs.ref(target)['sha256']}
  target=F/'node-2/journal/common-fees-next.json';value=self.fs.value(target)
  value['entries'] += [{'assignment':contract['slot'],'packet':name,'outpoint':'gc2-reservation'} for name in self.gc2.packet_names()]
  value['entries'].append({'assignment':contract['slot'],'packet':'gc2-panel-c1.packet','outpoint':'ab'*64+':0'})
  self.fs.add(target,value,replace=True);proposed=self.fs.add(attempt/'worker-stage/node-2-common-fees-next.json',value)
  files.append({'target':str(target),'previous':None,'proposed':proposed})
  self.protected[str(target.parent)][target.name]={'bytes':len(self.fs.files[target]),'sha256':self.fs.ref(target)['sha256']}
  stage=self.fs.add(attempt/'worker-stage/install-review.json',{'assignment':cal['assignment'],'source':copy.deepcopy(self.head),
   'slot':contract['slot'],'namedPackets':165,'runtimeFilesChanged':0,'requiresControlledRestart':True,
   'reservedServiceUnits':sum(v['units'] for v in contract['policy']['stages']),
   'selectedFunding':{'reservation':contract['reservation'],'slot':contract['slot'],'funded':True,'point':self.head['block']},
   'workers':workers,'files':files})
  native=self.fs.add(attempt/'worker-stage/installed-native.json',{'stageReference':stage,'job':job,'contract':contract})
  op=self.fs.add(attempt/'worker-stage/installed-operation.json',{'schema':'same-claim-gc2-runtime-install-operation-v1','status':'PASS',
   'helper':{'path':str(self.scope.OWNER),'sha256':self.scope.OWNER_SHA},'receiptProducer':{'path':str(self.scope.OWNER),'sha256':self.scope.OWNER_SHA},'nativeInstallation':native})
  self.c['gc2Installation']={'stage':stage,'job':job,'nativeInputs':native,'operation':op}
  self.gc2_sponsor='misakadev:explicit-synthetic-gc2-sponsor'
  self.original_public.append({'address':self.gc2_sponsor,'outpoint':points[0],
   'utxoEntry':{'amount':1000000,'scriptPublicKey':'000076c440'+contract['booking']['sponsor']+'88a6','blockDaaScore':20,'isCoinbase':False}})

 def make_scope(self,head):
  s=copy.deepcopy(self.source_scope);head10=dict(head,parentStateRoot=head['palwCommitment']);s['source']=head10
  self.proof['blockHash']=head['block'];self.proof['header']['hash']=head['block'];self.proof['header']['palwStateRoot']=head['palwCommitment']
  self.proof['header']['blueScore']=head['blue'];self.proof['header']['daaScore']=head['daa']
  seq=len([p for p in self.fs.files if 'offline-pipeline-scope-' in p.name]);prefix=E/f'offline-pipeline-scope-{self.family}-{seq}'
  proofref=self.fs.add(prefix.with_suffix('.proof.json'),self.proof)
  source_rows=self.scope.authenticated_rows([self.proof]*4,head10,self.reader)
  cal=self.reader.decode_calendar(source_rows);contract=self.k.source_contract(source_rows,cal)
  stage=self.k.stage_reservation(source_rows,cal['assignment']);guard=self.k.next_guard(cal,stage,head10)
  certified=self.scope.certified_successor_opening(source_rows,head10,cal,contract,stage,self.k,self.eligibility)
  committed={'point':head['parent'],'root':head['palwCommitment'],'committedBy':head['block']}
  evidence={'before':{'checkpoint':head10},'after':{'checkpoint':head10},'allFourRowsEqual':True,'allFourPublicCoinsEqual':True,
   'allFourNativePreimagesAndCanonicalAuxRootsVerified':True,'nativeCalendarSourceProofs':[proofref]*4,
   'committedState':committed,'publicCoinsByNode':[copy.deepcopy(self.original_public) for _ in range(4)]}
  source_ref=self.fs.add(prefix.with_suffix('.evidence.json'),evidence)
  cfg=self.fs.add(prefix.with_suffix('.config.json'),{'fixture':'current cohort configuration reference'})
  s.update(schema='same-claim-native-worker-'+('future' if self.family=='future' else 'gc2')+'-scope-v1',
   allowedPurposeOrdinals=[0,1,2],
   helper=self.fs.ref(self.g.SCOPE),runtimeHelper=self.fs.ref(self.b.CONTEXT),runtimeContext=self.context_ref,
   cohortConfig=cfg,preparationHelper=self.fs.ref(self.g.SCOPE),dependencies=[self.fs.ref(self.g.SCOPE),self.fs.ref(self.g.ELIGIBILITY),self.fs.ref(self.g.PRODUCER)],
   packetParser=self.fs.ref(self.g.PACKETS),packetEligibility=self.fs.ref(self.g.ELIGIBILITY),producerPolicy=self.fs.ref(self.g.PRODUCER),
   nativeSources=self.eligibility.validate_source(self.candidate,self.w),calendar=cal,stageReservation=stage,nativeContract=contract,nativeBoundaries=guard,
   sourceEvidence=source_ref,sourceProof=proofref,sourceProofs=[proofref]*4,committedState=committed,
   beforeBlue=5750,beforeDaa=2957,successorBoundary=self.scope.boundary_scope(head10,cal,contract,5750,2957,certified))
  for fee in s['fees']:
   path=Path(fee['plan']['path']);fee['plan']=self.fs.ref(path)
  if self.family=='gc2':
   binding=self.c['gc2Installation'];group=self.scope.gc2_installed_group(self.c,source_rows,head10,cal,binding['stage'],binding['job'],self.gc2_sponsor,self.gc2)
   source=group['installation']['source'];block=self.blocks[source['block']]
   s.update(gc2Parser=self.fs.ref(self.g.GC2),gc2NativeSources=self.gc2.validate_source(self.candidate,self.w),gc2Groups=[group],
    gc2Contracts={group['contract']['slot']:group['contract']},maximumGc2WorkerTransactions=group['maximumPayments'],
    maximumAllGc2FeeSompi=group['maximumAllFeeSompi'],gc2InstallSourceBlocks=[copy.deepcopy(block) for _ in range(4)])
  return self.fs.add(prefix.with_suffix('.json'),s)

 def make_paid_group(self):
  w=self.w;cal=self.source_scope['calendar'];assignment=cal['assignment'];run=E/f'offline-paid-graph-{self.family}'
  attempt=run/'attempt-01';claim='cd'*64;slot=1;reservation='ce'*64
  original=list(self.state['nodes'][0]['pool'].values());txs=[];self.pool={};self.fees={};self.coins={}
  existing={self.b.token(v['outpoint']):v for v in self.state['nodes'][0]['publicUtxos']}
  reference=b'MOE2REF2'+bytes.fromhex(claim)+b'\x01'*32+b'\x02'*64+slot.to_bytes(8,'big')+bytes.fromhex(reservation)+b'fixture-context'
  payloads=[b'TB1ORG01'+b'explicit-offline-body',reference,b'FOW1PR01'+b'explicit-offline-program',b'G14SUP02'+b'explicit-offline-supplier']
  for i,t in enumerate(original):
   tx=dict(copy.deepcopy(t),id='00'*64);tx.update(subnetworkId=w.LIFECYCLE,payload=payloads[i].hex());tx['id']=w.transaction_id(tx)
   txs.append(tx);self.pool[tx['id']]={k:v for k,v in tx.items() if k!='id'};self.fees[tx['id']]=250000
   token=self.b.token(tx['inputs'][0]['previousOutpoint']);self.coins[token]=copy.deepcopy(existing[token])
  pinned='da'*64;parent='db'*64
  for value,blue,par in [(pinned,self.head['blue']-2,parent),(parent,self.head['blue']-3,self.head['parent'])]:
   body=copy.deepcopy(self.initial_block);body['header'].update(hash=value,blueScore=blue,daaScore=self.head['daa']-2)
   body['verboseData']['selectedParentHash']=par;self.blocks[value]=body
  stage_path=attempt/'outbox'/assignment/'original.json'
  stage=self.fs.add(stage_path,{'genesis':self.head['genesis'],'pinned_block':pinned,'source_parent':parent,'transactions':txs})
  parsed=self.q.inspect(self.fs.value(stage_path),w)
  self.claim=claim;self.parsed=parsed
  job=self.fs.add(attempt/'job.json',{'genesis':self.head['genesis'],'assignment':assignment,'slot':1,'expiry':self.head['daa']+1000,'quoteEnd':self.head['daa']+1200})
  manifest=self.fs.add(run/'native-manifest.json',{'genesis':self.head['genesis'],'assignments':[{'assignment':assignment,'shared_exec':False,
   'request':str(attempt/'registration-authority.json'),'mine_request':str(attempt/'miner-authority.json')}]})
  top=self.fs.value(F/'local-nodes.json')
  config=self.fs.add(run/'config.json',{'run':str(run),'runtimeContext':self.context_ref,'cli':self.c['cliBinary'],'genesis':self.head['genesis'],
   'paidProfileArgs':top['profile'][1:],'p2Profile':self.profile_path,'capacity':self.capacity})
  prefix=self.o.command_prefix(self.c,self.fs.value(config['path']),1)
  argv=prefix+['mining','mine-paid-series','--manifest',manifest['path'],'--outbox',str(attempt/'outbox'),'--checkpoint',str(self.head['daa'])+':'+self.head['block']]
  command=self.fs.add(run/'commands.json',{'context':config,'commands':[{'name':'mine-series','node':1,'argv':argv,'background':True}]})
  intent=self.fs.add(run/'observer-intent.json',{'kind':'mutation-intent','command':command,'index':0,'argv':argv,'node':1,'stdinSeedPath':None,'privateBytesRecorded':False})
  source=copy.deepcopy(self.head)
  common={'context':config,'runtimeContext':self.context_ref,'cli':self.c['cliBinary'],'role':'mine-series','node':1,'argv':argv,'source':source,'intent':intent}
  scope=self.fs.add(run/'observer-scope.json',dict(common,schema='same-claim-native-observer-scope-v1',command=command,commandIndex=0,
   operatorScanExceptionGranted=False,pacerScopeReviewStillRequired=True,paths={'--manifest':manifest['path'],'--outbox':str(attempt/'outbox')},publicSources=[manifest]))
  log=run/'observer.log';self.fs.add(log,data=b'EXPLICIT OFFLINE FINISHED OBSERVER\n')
  receipt=self.fs.add(run/'observer-receipt.json',dict(common,schema='same-claim-native-observer-process-v1',state='started',scope=scope,
   selectedAcceptanceVerified=False,operatorScanExceptionGranted=False,pid=999001,log=str(log)))
  row=self.o.receipt_scope(self.c,receipt,config)
  observer=self.fs.add(run/'observer-pacing-scope.json',{'schema':'same-claim-native-observer-pacing-scope-v1','helper':self.fs.ref(E/'native_paid_observer_scope_v7.py'),
   'runtimeHelper':self.fs.ref(self.b.CONTEXT),'runtimeContext':self.context_ref,'candidate':self.c['candidate'],
   'grantsPacketOrPermitAuthority':False,'privateKeyReads':0,'signatures':0,'submissions':0,'seriesConfig':config,'observers':[row]})
  spec={'stage':stage,'observerReceipt':receipt,'job':job,'kind':'original','claim':claim}
  self.group=self.paid.group_binding(spec,observer,w,self.q)
  return spec,observer

 def make_plan(self,scope_ref,group,observer,previous=None):
  txs=[] if group is None else [{'txid':t['id'],'kind':'native-original','feeSompi':self.fees[t['id']],
   'publicEvidence':[group['stage'],group['observerReceipt'],group['job']]} for t in self.parsed['transactions']]
  return {'schema':'same-claim-native-paid-group-advance-plan-v1','purpose':'EXPLICIT OFFLINE FUNCTION GRAPH',
   'runtimeContext':self.context_ref,'parent':{k:self.head[k] for k in ('block','blue','daa')},'mode':'empty' if group is None else 'transactions',
   'children':3,'minimumChildren':1 if group is None else 3,'stopAtSuccessor':True,'beforeBlue':5750,'beforeDaa':2957,
   'stopAtDaa':None,'maxWallSeconds':600,'transactions':txs,'addresses':sorted({v['address'] for v in self.coins.values()}),
   'boundsEvidence':[scope_ref],'queriesBefore':[],'queriesEach':[],'queriesAfter':[],'workerScope':scope_ref,
   'observerScope':observer,'group':group,'previousOperation':previous}

 def coinbase(self,marker=None):
  cb=copy.deepcopy(self.initial_block['transactions'][0]);p=bytes.fromhex(cb['payload']);end=19+p[18]
  cb['payload']=(p[:end]+(bytes.fromhex(marker) if marker is not None else b'')).hex();return cb

 def update_templates(self,orders):
  template=json.loads((PT/'node-1-native-proposal.json').read_bytes());self.templates=[]
  for order in orders:
   v=copy.deepcopy(template);v['block']['header'].update(parentsByLevel=[[self.head['block']]],blueScore=self.head['blue']+1,
    daaScore=self.head['daa']+1,palwStateRoot=self.head['palwCommitment'])
   v['block']['transactions']=[self.coinbase(self.claim if order else None)]+[dict(copy.deepcopy(self.pool[t]),id=t) for t in order]
   self.templates.append(v)

 def pool_entries(self):
  return [{'transaction':dict(copy.deepcopy(t),verboseData={'transactionId':txid}),'fee':self.fees[txid],'is_orphan':False}
          for txid,t in self.pool.items()]

 def block_proof(self,head):
  p=copy.deepcopy(self.proof);p['blockHash']=head['block'];p['header'].update(hash=head['block'],blueScore=head['blue'],daaScore=head['daa'],palwStateRoot=head['palwCommitment'])
  return p

 def request(self,peer,method,args=None):
  self.rpc_calls.append((peer.node,method,copy.deepcopy(args)))
  dag={'sink':self.head['block'],'virtualDaaScore':self.head['daa']+1}
  if method=='getBlockDagInfo':return dag
  if method=='getInfo':return {'isSynced':True,'p2pId':'synthetic-peer-'+str(peer.node)}
  if method=='getPalwNodeStatus':return {'pruningImportStable':True,'importSessionAvailable':True,'importSessionPhase':'idle',
   'genesisHash':self.head['genesis'],'consensusParamsId':self.head['params'],'consensusScheduleId':self.head['schedule']}
  if method=='getConnectedPeerInfo':return {'peerInfo':[{'address':{'ip':'127.0.0.1'},'is_ibd_peer':False}]}
  if method=='getMempoolEntries':return {'mempoolEntries':self.pool_entries()}
  if method=='getBlockTemplate':return copy.deepcopy(self.templates[peer.node-1])
  if method=='getBlock':
   check(args['hash'] in self.blocks,'unknown synthetic selected source '+args['hash']);return {'block':copy.deepcopy(self.blocks[args['hash']])}
  if method=='getPalwStateProof':
   check(args=={'blockHash':self.head['block'],'collection':'kernel-aux-v32'},'unexpected public proof query');return self.block_proof(self.head)
  if method=='getPalwFenceSchedule':
   if args['view']=='isolated-gc2-profile-v1':return {'available':True,'found':True,'viewJson':json.dumps(self.profile)}
   if args['view']=='gc2-original-review-v1':
    encoded=(self.w.u32(4)+b''.join(self.w.encode(t) for t in self.parsed['transactions'])).hex()
    check(args['key']==f"{self.head['block']}/{self.head['blue']+1}/{self.head['daa']+1}/{encoded}",'native Original preview key/bytes differ')
    return {'available':True,'found':True,'nowDaa':self.head['daa'],'viewJson':json.dumps({'version':1,'point':self.head['block'],
     'candidateBlue':self.head['blue']+1,'candidateDaa':self.head['daa']+1,'claim':self.claim,'canonicalAttempt':self.parsed['job']['attempt'],
     'signedTransactions':[self.paid.signed_hash(t,self.w) for t in self.parsed['transactions']]})}
   raise AssertionError('unexpected native source view '+str(args))
  if method=='getPalwAcceptanceReads':
   out=[]
   for token in args['outpoints']:
    coin=self.coins.get(token)
    if coin is None:out.append({'outpoint':token,'present':False});continue
    u=coin['utxoEntry'];spk=u['scriptPublicKey'];out.append({'outpoint':token,'present':True,'amount':u['amount'],
     'scriptVersion':int(spk[:4],16),'scriptHex':spk[4:],'blockDaaScore':u['blockDaaScore'],'isCoinbase':u['isCoinbase']})
   return {'available':True,'sink':self.head['block'],'virtualDaa':self.head['daa']+1,'reserveBalances':[],'outpoints':out}
  if method=='getUtxosByAddresses':return {'entries':[copy.deepcopy(v) for v in self.coins.values()]}
  if method=='getVirtualChainFromBlock':
   check(args['startHash']==self.initial_head['block'],'unknown history origin')
   accepted=[]
   for index,block in enumerate(self.edges):
    ids=[txid for txid,at in self.inclusions.items() if at+1==index]
    if ids:accepted.append({'acceptingBlockHash':block,'acceptedTransactionIds':sorted(ids)})
   return {'removedChainBlockHashes':[],'addedChainBlockHashes':list(self.edges),'acceptedTransactionIds':accepted}
  raise AssertionError('unknown RPC transport '+method)

 def install_transports(self):
  stack=self.stack
  stack.enter_context(patch.object(self.b,'runtime_owner',lambda:self.c['runtimeOwner']))
  stack.enter_context(patch.object(self.b,'module',lambda:self.c['m']))
  original_newdir=self.b.newdir
  def newdir(path):
   check(path.is_relative_to(self.tmp) and not path.exists(),'isolated evidence output only');path.mkdir()
  stack.enter_context(patch.object(self.b,'newdir',newdir))
  env=load_module(E/'native_stack_runtime_v2.py','graph_env_'+self.family)
  replay=load_module(B/'test_independent_native_producer_policy_v1.py','graph_process_transport_'+self.family)
  buffers={r['pid']:replay.raw_environment(r['argv'],r['environment']) for r in self.state['processes']['nodes']}
  def environment(pid,driver):check(pid in buffers,'unknown PID kernel read');return env.public_environment(buffers[pid],driver)
  stack.enter_context(patch.object(env,'process_environment',environment))
  # The actual pinned module is returned with only its kernel read substituted.
  old_policy_module=self.policy.module
  stack.enter_context(patch.object(self.policy,'module',lambda p,h:env if p==self.policy.STACK and h==self.policy.STACK_SHA else old_policy_module(p,h)))
  old_g_module=self.g.module
  def gm(path,digest,name):
   if path==self.g.PRODUCER:
    check(self.fs.ref(path)['sha256']==digest,'producer module pin changed');return self.policy
   return old_g_module(path,digest,name)
  stack.enter_context(patch.object(self.g,'module',gm))
  def popen(command,**kwargs):
   check(command[0]==sys.executable and command[1]=='-B' and command[2]==str(E/'pace_to_native_read_retry_v2.py'),
         'unexpected process transport command')
   check(command[3:5]==['--blocks','1'] and command[5]=='--before-blue','only one original native child is modelled')
   check(len(command) in (7,9) and (len(command)==7 or command[7]=='--require-transaction'),'unexpected native process argument')
   self.process_calls.append(copy.deepcopy(command));graph=self
   class Child:
    pid=900000+len(graph.process_calls)
    def wait(self,timeout):check(timeout==320,'native original timeout changed');graph.advance(command);return 0
   return Child()
  # Per-module process transport; global subprocess remains forbidden except
  # immutable Git-object byte reads handled above. No command is launched.
  stack.enter_context(patch.object(self.g,'subprocess',SimpleNamespace(Popen=popen,DEVNULL=subprocess.DEVNULL,STDOUT=subprocess.STDOUT)))

 def advance(self,command):
  required=command[8] if len(command)==9 else None
  old=copy.deepcopy(self.head);order=list(reversed(self.pool))
  check((required in self.pool) if self.pool else required is None,'native permit does not bind modeled pending set')
  self.permit={'value':{'sink':old['block'],'daa':old['daa']+1}}
  if required is not None:self.permit['value']['transactionId']=required
  txs=[dict(copy.deepcopy(self.pool[t]),verboseData={'transactionId':t}) for t in order]
  marker=self.claim if order else None;coinbase=self.coinbase(marker)
  block=hashlib.sha3_512((old['block']+'/offline-child/'+str(len(self.edges))).encode()).hexdigest()
  self.head=dict(old,block=block,parent=old['block'],blue=old['blue']+1,daa=old['daa']+1)
  header=copy.deepcopy(self.initial_block['header']);header.update(hash=block,blueScore=self.head['blue'],daaScore=self.head['daa'],
    palwStateRoot=self.head['palwCommitment'],utxoCommitment=self.head['utxoCommitment'])
  self.blocks[block]={'header':header,'verboseData':{'isChainBlock':True,'isHeaderOnly':False,'selectedParentHash':old['block']},'transactions':[coinbase]+txs}
  for txid in order:
   t=self.pool.pop(txid);self.inclusions[txid]=len(self.edges)
   source=self.coins.pop(self.b.token(t['inputs'][0]['previousOutpoint']))
   for index,out in enumerate(t['outputs']):
    self.coins[txid+':'+str(index)]={'address':source['address'],'outpoint':{'transactionId':txid,'index':index},
     'utxoEntry':{'amount':out['value'],'scriptPublicKey':out['scriptPublicKey'],'blockDaaScore':self.head['daa'],'isCoinbase':False}}
  self.edges.append(block);clock=self.fs.value(V/'clock.json');clock['timestampMs']+=1000;self.fs.add(V/'clock.json',clock,replace=True)
  self.update_templates([list(self.pool)]*4)

 def prepare(self,plan,out):
  p=self.paid.validate_plan(plan,self.g,self.b)
  return self.paid.prepare_context(p,self.g,self.b,self.w,self.k,self.o,self.q,out)

 def run(self):
  out=self.tmp/(self.family+'-operation');base,c,source,wire_sources,observers,h,static,permit=self.prepare(self.plan,out)
  check(c['nativePermitRule']==permit and c['actualIncluded'] is h['included'] and c['retainedPrimaryIntents'] is h['intents'],
        'paid context did not bind exact mutable history before observation')
  c.update(gc2ReadAuthorities=h['authorizations'],gc2ReadPrimary=h['intents'])
  issued,included,authorized,edges=h['issued'],h['included'],h['authorizations'],h['edges']
  first=None;receipts=[]
  for index in range(3):
   before=self.g.observe(c,base,self.b,self.w,issued,full=True)
   if first is None:first=before
   before['edgeAuthorizations']=self.g.authorize(c,base,self.b,self.w,self.k,before,h['intents'],authorized,included)
   before['paidGroupReviews']=self.paid.group_gate(c,self.g,self.b,self.w,self.q,before,h['groups'],authorized,included)
   before['boundaryReview']=self.g.future_boundary(c,base,self.b,self.w,self.k,before,authorized,included,edges)
   self.paid.retain_observed_bytes(before,issued)
   receipt,after=self.g.advance_edge(c,base,self.b,self.w,before,index+1,out,{},issued)
   edges.append(receipt);receipts.append(receipt)
   markers=self.paid.record_paid_inclusion(c,self.g,self.b,self.w,self.q,before,after,receipt,issued,included,len(edges)-1)
   if index==0:
    result=self.g.load(self.g.checked(receipt))
    check(result['actualTransactionIds']==list(reversed(before['selectedTransactionOrder'])) and result['proposalMatchedActualBody'] is False,
          'actual native order was relabeled as the earlier proposal')
    check(len(markers)==1 and markers[0]['ids']==self.parsed['transactionIds'],'actual selected group marker missing')
   else:check(not markers and not self.g.load(self.g.checked(receipt))['actualTransactionIds'],'proof tail contains unexpected body')
  proof,complete=self.g.acceptance_proof(c,dict(base,parent=self.plan['parent']),self.b,first,after,edges,issued,included,authorized,out)
  check(set(complete)==set(h['intents']) and all(complete.values()),'actual inclusion did not receive exact two proof children')
  self.paid.past_chain(c,self.g,self.b,self.w,self.q,after,self.plan['parent'],edges,issued,included)
  planref=self.paid.save(out/'plan.json',self.plan)
  op=self.paid.save(out/'operation.json',{'schema':'same-claim-native-paid-group-advance-operation-v1','status':'PASS',
   'helper':self.fs.ref(E/Path(self.paid.__file__).name),'plan':planref,'runtimeContext':self.context_ref,'candidate':c['candidate'],
   'permitAbsent':True,'floorParentAbsent':True,'workerAssignment':c['workerScope']['calendar']['assignment'],
   'edges':edges,'newEdges':edges,'originParent':self.plan['parent'],'groups':h['groups'],'ordinaryIntents':h['intents'],
   'after':self.paid.save(out/'after.json',after),'beforeBlue':self.plan['beforeBlue'],'beforeDaa':self.plan['beforeDaa'],
   'issuedTransactions':issued,'includedTransactions':included,'authorizations':authorized,'futureState':self.paid.state(c)})
  next_scope=self.make_scope(self.head);nextplan=self.make_plan(next_scope,None,self.observer_ref,op)
  base2,c2,_,_,_,h2,_,_=self.prepare(nextplan,self.tmp/(self.family+'-continuation'))
  c2.update(gc2ReadAuthorities=h2['authorizations'],gc2ReadPrimary=h2['intents'])
  current=self.g.observe(c2,base2,self.b,self.w,h2['issued'],full=True)
  self.paid.past_chain(c2,self.g,self.b,self.w,self.q,current,h2['originParent'],h2['edges'],h2['issued'],h2['included'])
  check(current['nativeProducerAdmission']['requiredPaidGroups']==[] and len(c2['retainedPrimaryIntents'])==4,
        'continuation either lost retained primary authority or invented pending admission')
  self.completed=SimpleNamespace(c=c,base=base,h=h,first=first,after=after,edges=edges,issued=issued,included=included,
   continuation=c2,operation=op,proof=proof,complete=complete)
  return {'family':self.family,'graph':'scope→paid context→worker observe→group gate→real one-edge function→actual inclusion→two tails→acceptance→context continuation',
   'nativeProcessTransports':len(self.process_calls),'actualProcessesLaunched':0,'rpcTransportReads':len(self.rpc_calls),
   'receiptTransactionCounts':[len(self.g.load(self.g.checked(r))['actualTransactionIds']) for r in receipts],
   'actualOrderDiffersFromPreproposal':True,'completeByTransaction':complete,'realNativeAdmissionClaimed':False}


def main(out):
 paths=[p for p in B.glob('*.py') if p.name.startswith(('native_','advance_','prepare_'))]+[Path(__file__).resolve()]
 paths += [FIX/'SAVED_PUBLIC_SOURCE_MANIFEST.json',FIX/'paid_native/SOURCE_REFERENCES.json',B/'test_independent_native_producer_policy_v1.py']
 pins={str(p):sha(p) for p in paths};graphs=[]
 with contextlib.ExitStack() as guard:
  for name in ('run','Popen','call','check_call','check_output'):guard.enter_context(patch.object(subprocess,name,denied))
  for name in ('socket','socketpair','create_connection'):guard.enter_context(patch.object(socket,name,denied))
  for name in ('system','popen','kill','fork','forkpty','posix_spawn','posix_spawnp','execv','execve','execvp','execvpe'):
   if hasattr(os,name):guard.enter_context(patch.object(os,name,denied))
  guard.enter_context(patch.object(ctypes,'CDLL',denied));guard.enter_context(patch.object(sys,'dont_write_bytecode',True))
  with tempfile.TemporaryDirectory(prefix='future-paid-graph-',dir=B) as root:
   for family in ('future','gc2'):
    with contextlib.ExitStack() as stack:
     graph=None
     def run():
      nonlocal graph
      graph=Graph(family,Path(root),stack);graphs.append(graph.run())
     case(family+' complete actual-function graph',run)
     if graph is None or not hasattr(graph,'completed'):continue
     done=graph.completed;g,p,w,b=graph.g,graph.paid,graph.w,graph.b
     firstedge=g.load(g.checked(done.edges[0]));first=g.load(g.checked(firstedge['before']));after=g.load(g.checked(firstedge['after']))
     def rejected_result(field,value):
      changed=copy.deepcopy(firstedge);changed[field]=value;p.paid_edge_body(done.c,g,b,w,graph.q,first,after,changed,{})
     case(family+' rejects stale preproposal order as actual receipt',lambda:rejected_result('actualTransactionIds',first['selectedTransactionOrder']),'actual paid edge bytes/order/anchor differ')
     case(family+' rejects old or other helper receipt',lambda:rejected_result('receiptProducer',{'path':'/unreviewed','sha256':'0'*64}),'unrecognized native producer edge receipt')
     case(family+' rejects changed required transaction',lambda:rejected_result('requiredTransactionId','ff'*64),'actual paid edge bytes/order/anchor differ')
     case(family+' rejects marker provenance removal',lambda:rejected_result('actualPaidMarkers',[]),'actual paid marker receipt differs')
     bad=copy.deepcopy(after);bad['nodes'][0]['body']['transactions'].pop()
     case(family+' rejects one-node actual body drift',lambda:p.paid_edge_body(done.c,g,b,w,graph.q,first,bad,firstedge,{}),'four actual native selected bodies differ')
     bad=copy.deepcopy(after)
     for row in bad['nodes']:row['body']['transactions'].pop()
     case(family+' rejects actual group partial selection',lambda:p.paid_edge_body(done.c,g,b,w,graph.q,first,bad,firstedge,{}),'part of a paid group')
     bad=copy.deepcopy(first);bad['paidGroupReviews'][0]['nativeReview']['expectedMarker']='ef'*64
     case(family+' rejects actual marker for another group',lambda:p.paid_edge_body(done.c,g,b,w,graph.q,bad,after,firstedge,{}),'actual selected child changed native paid marker')
     case(family+' rejects duplicate actual inclusion on continuation',lambda:p.paid_edge_body(done.c,g,b,w,graph.q,first,after,firstedge,done.included),'previously included native transaction returned')
     missing=copy.deepcopy(done.issued);missing.pop(next(iter(missing)))
     case(family+' past chain rejects missing observed bytes',lambda:p.past_chain(done.c,g,b,w,graph.q,done.after,graph.plan['parent'],done.edges,missing,done.included),'continuation does not end at actual held parent')
     alias=copy.deepcopy(done.included);alias[next(iter(alias))]=1
     case(family+' past chain rejects stale proposal-derived edge index',lambda:p.past_chain(done.c,g,b,w,graph.q,done.after,graph.plan['parent'],done.edges,done.issued,alias),'continuation does not end at actual held parent')
     check(len(graph.process_calls)==3,'negative review unexpectedly invoked a child transport')
 case('all operational source and suite hashes unchanged',lambda:check(all(sha(p)==h for p,h in pins.items()),'source changed during offline graph'))
 case('global native/process/network denials remained unused',lambda:check(not FORBIDDEN,'forbidden API attempted'))
 value={'schema':'future-paid-producer-function-graph-review-v1','status':'PASS' if all(v['status']=='PASS' for v in RESULTS) else 'FAIL',
  'cases':len(RESULTS),'results':RESULTS,'sourcePins':pins,'graphs':graphs,'forbiddenCalls':FORBIDDEN,
  'actualNativeCalls':0,'actualProcessesLaunched':0,'signatures':0,'submissions':0,'actualClockWrites':0,
  'scope':'Real current Python function graph over saved public native source/61fee proof plus explicitly synthetic paid/native-outcome transport. No real acceptance or settlement inferred.'}
 with out.open('x') as f:json.dump(value,f,sort_keys=True,indent=2);f.write('\n')
 print(json.dumps({'status':value['status'],'cases':len(RESULTS),'out':str(out)}),flush=True)
 if value['status']!='PASS':raise SystemExit(1)

if __name__=='__main__':
 a=argparse.ArgumentParser();a.add_argument('--out',type=Path,required=True);main(a.parse_args().out)
