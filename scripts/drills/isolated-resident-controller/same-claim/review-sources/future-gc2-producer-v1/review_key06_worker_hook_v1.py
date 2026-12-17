#!/usr/bin/env python3
"""Real future/GC2 authorize -> retained KEY06 verifier connection, offline only.

The independently reviewed public fixture creates synthetic four-seat native
command/packet/funding records. Only its output root is mapped to a virtual E.
Actual worker module loading and digest checks, wire/funding checks, retained
authority replay and four-peer preview checks run unchanged. File and current
authenticated-row/RPC transports are explicit fixtures; no signatures, native
processes, transactions or clocks are produced. This is not native acceptance.
"""
from __future__ import annotations
import argparse, ast, contextlib, copy, ctypes, hashlib, importlib.util, json
import os, socket, subprocess, sys, tempfile, types
from pathlib import Path
from unittest.mock import patch

B=Path(__file__).resolve().parent
ROOT=B.parents[1]
KEY=ROOT/'downstream_p2_audit_01/key06_primary_authority_03'
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
SHA='98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0'
RESULTS=[]
FORBIDDEN=[]

def load(p,name):
 s=importlib.util.spec_from_file_location(name,p);m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def need(v,msg):
 if not v:raise AssertionError(msg)
def denied(*a,**k):
 FORBIDDEN.append(repr(a)[:200]);raise AssertionError('external native/process/network API denied')
def case(name,fn,error=None):
 caught=None
 try:fn();good=error is None
 except BaseException as exc:caught=repr(exc);good=error is not None and error in str(exc)
 value={'name':name,'status':'PASS' if good else 'FAIL','error':caught,'expectedError':error}
 RESULTS.append(value);print(json.dumps(value),flush=True)


class Hook:
 def __init__(self,family,stack,graph):
  self.family=family;self.fs=graph.Files();graph.install_sources(self.fs)
  self.fs.add(E/'native_key06_primary_authority_v1.py',data=(KEY/'native_key06_primary_authority_v1.py').read_bytes())
  self.fs.install(stack)
  # All synthetic retained writes stay in memory; immutable production bytes
  # are loaded from the exact E path with the real import-and-SHA implementation.
  original={k:getattr(Path,k) for k in ('write_bytes','write_text','mkdir')}
  def virtual(p):return p==E or E in p.parents
  def bytes_write(p,data):
   if not virtual(p):return original['write_bytes'](p,data)
   need(p not in (E/'native_key06_primary_authority_v1.py',E/'native_worker_wire.py'),'source write refused')
   self.fs.add(p,data=data,replace=True);return len(data)
  def text_write(p,text,*a,**kw):
   if not virtual(p):return original['write_text'](p,text,*a,**kw)
   return bytes_write(p,text.encode(kw.get('encoding') or 'utf-8'))
  def mkdir(p,*a,**kw):
   if not virtual(p):return original['mkdir'](p,*a,**kw)
   self.fs.dirs.add(p);self.fs.dirs.update(p.parents)
  for name,fn in (('write_bytes',bytes_write),('write_text',text_write),('mkdir',mkdir)):
   stack.enter_context(patch.object(Path,name,fn))
  fixture=load(KEY/'test_native_key06_primary_authority_v1.py','key06_hook_fixture_'+family)
  fixture.MAIN=E/'native_key06_primary_authority_v1.py';fixture.WIRE=E/'native_worker_wire.py'
  text=(KEY/'test_native_key06_primary_authority_v1.py').read_text();tree=ast.parse(text)
  cls=next(v for v in tree.body if isinstance(v,ast.ClassDef) and v.name=='Key06AuthorityTests')
  setup=next(v for v in cls.body if isinstance(v,ast.FunctionDef) and v.name=='setUp')
  source=ast.get_source_segment(text,setup)
  old="self.r.E=self.root/'E';self.r.E.mkdir()"
  need(source.count(old)==1,'fixture root adaptation no longer exact')
  # This modifies fixture setup only. No production decision/function is edited.
  source=source.replace(old,'self.r.E=E;self.r.E.mkdir()')
  ns=dict(fixture.__dict__,E=E);exec(compile(source,'<retained-fixture-virtual-root-only>','exec'),ns)
  fixture.Key06AuthorityTests.setUp=ns['setUp']
  self.f=fixture.Key06AuthorityTests();self.f.setUp();stack.callback(self.f.doCleanups)
  self.w=self.f.w
  name='advance_same_claim_workers_future_v6.py' if family=='future' else 'advance_same_claim_workers_gc2_v5.py'
  self.g=load(E/name,'key06_hook_worker_'+family)
  self.b=load(E/'advance_same_claim_current_gc2_v2.py','key06_hook_base_'+family)
  self.policy=load(E/'native_worker_producer_policy_v1.py','key06_hook_policy_'+family)
  self.c=self.f.ctx;self.c['producerPolicy']=self.policy;self.c['workerEntries']={}
  if family=='gc2':
   # No GC2 transaction is authorized by this fixture; real GC2 budgets still run.
   self.f.scope.update(maximumGc2WorkerTransactions=165,maximumAllGc2FeeSompi=1000000,gc2Contracts={})
   self.f.scope_ref=self.f.write('scope.json',self.f.scope)
   self.f.pending_change(lambda value:value.update(workerScope=self.f.scope_ref))
  self.all_authorized={};self.preview_calls=[]
  self.callbacks=self.f.callbacks()
  self.original_public=self.callbacks['public_rows']
  stack.enter_context(patch.object(self.g,'public_rows',self.source_transport))
  hook=self
  class Peer:
   def __init__(self,port,timeout):
    need(38120<=port<=38123 and timeout==90,'unreviewed RPC endpoint');self.index=port-38120
   def close(self):pass
  self.c['audit']=types.SimpleNamespace(WsRpc=Peer,request=self.rpc)
  self.refresh_observation()

 def source_transport(self,c,head):return self.original_public(c,head)

 def rpc(self,peer,method,args=None):
  head=self.f.observed['checkpoint']
  if method=='getBlockDagInfo':return {'sink':head['block'],'explicitSyntheticTransport':True}
  need(method=='getPalwFenceSchedule' and args['view']=='tb1-key-binding-preview','unexpected native method')
  self.preview_calls.append({'node':peer.index+1,'method':method,'key':args['key']})
  return self.callbacks['native_four'](self.c,head,method,args)[peer.index]

 def refresh_observation(self):
  f=self.f;observed=f.observed;pool=observed['nodes'][0]['pool']
  points={self.b.token(i['previousOutpoint']) for tx in pool.values() for i in tx['inputs']}
  coins=[v for v in f.coins if self.b.token(v['outpoint']) in points]
  reads=[]
  for coin in coins:
   u=coin['utxoEntry'];reads.append({'outpoint':self.b.token(coin['outpoint']),'present':True,
    'amount':u['amount'],'scriptVersion':int(u['scriptPublicKey'][:4],16),'scriptHex':u['scriptPublicKey'][4:],
    'blockDaaScore':u['blockDaaScore'],'isCoinbase':u['isCoinbase']})
  for txid,tx in pool.items():
   for i in range(len(tx['outputs'])):reads.append({'outpoint':txid+':'+str(i),'present':False})
  for row in observed['nodes']:
   row['transactions']=copy.deepcopy(row['pool']);row['publicUtxos']=copy.deepcopy(coins)
   row['backing']={'outpoints':copy.deepcopy(reads)}
  observed['selectedTransactions']={k:copy.deepcopy(v) for k,v in list(pool.items())[:3]}
  observed['selectedTransactionOrder']=list(observed['selectedTransactions'])
  observed['poolFees']={k:1000000 for k in pool}

 def authorize(self):
  primary={v['txid']:v for v in self.f.intents}
  return self.g.authorize(self.c,{'transactions':self.f.intents},self.b,self.w,None,
   self.f.observed,primary,self.all_authorized,self.c['actualIncluded'])

 def original_four(self):
  need(self.policy.KEY06==E/'native_key06_primary_authority_v1.py' and self.policy.KEY06_SHA==SHA,'worker verifier pin differs')
  result=self.authorize();need(len(result)==4 and len(self.preview_calls)==16,'all four actual preview replies per seat required')
  for txid,proof in result.items():
   native=proof['nativeKey06Authority']
   need(proof['kind']=='reviewed-key06-primary' and native['verifier']=={'path':str(self.policy.KEY06),'sha256':SHA},'typed verifier not connected')
   need(native['currentSource']==self.f.observed['checkpoint'] and native['origin']['allTransactionIds']==[v['id'] for v in self.f.txs],
    'original authority was not retained')
  self.original=copy.deepcopy(result)

 def remaining_three(self):
  f=self.f;tx=f.txs[0];self.c['actualIncluded'][tx['id']]=0
  for row in f.observed['nodes']:row['pool'].pop(tx['id'])
  f.observed['checkpoint'].update(block='0a'*64,parent=f.head['block'],blue=101,daa=51)
  f.observed['templateClocks']=[{'blue':102,'daa':52} for _ in range(4)]
  for row in f.observed['nodes']:
   row['template']['block']['header'].update(parentsByLevel=[['0a'*64]],blueScore=102,daaScore=52)
  f.rows[b'TB1/common-role/keys/v1/'+bytes.fromhex(f.assignment)+b'\x00']=b'explicit synthetic accepted seat zero'
  self.refresh_observation();start=len(self.preview_calls);result=self.authorize()
  need(set(result)=={v['id'] for v in f.txs[1:]} and len(self.preview_calls)-start==12,'remaining three exact per-edge previews required')
  for proof in result.values():
   native=proof['nativeKey06Authority']
   need(native['origin']['source']==f.head and native['currentSource']==f.observed['checkpoint'],'retained and current parents conflated')
   need(native['nativeQuery']['key'].startswith('0a'*64+'/52/'),'current native full payload preview was not refreshed')
  need(self.all_authorized[tx['id']]==self.original[tx['id']],'completed first packet authority was rewritten')

 @contextlib.contextmanager
 def restore(self):
  f=self.f;saved=(copy.deepcopy(f.observed),copy.deepcopy(f.intents),copy.deepcopy(f.pending),
   dict(self.fs.files),copy.deepcopy(self.c['actualIncluded']),copy.deepcopy(self.all_authorized),f.responses,self.original_public)
  try:yield
  finally:
   f.observed,f.intents,f.pending,self.fs.files,included,self.all_authorized,f.responses,self.original_public=saved
   self.c['actualIncluded']=included

 def change(self,fn):
  with self.restore():fn();self.authorize()

 def relabel(self,kind):self.f.intents[1]['kind']=kind

 def opaque(self,native_subnet=False):
  f=self.f;old=f.txs[1]['id'];tx=copy.deepcopy(f.txs[1])
  tx.update(subnetworkId='00'*20 if native_subnet else self.w.LIFECYCLE,payload=b'OPAQUE01'.hex())
  tx['id']=self.w.transaction_id(tx);value={k:v for k,v in tx.items() if k!='id'}
  for row in f.observed['nodes']:row['pool'].pop(old);row['pool'][tx['id']]=copy.deepcopy(value)
  f.intents[1]=dict(f.intents[1],kind='unknown-primary',txid=tx['id']);self.refresh_observation()

 def drift_preview(self):
  self.f.responses=self.callbacks['native_four'](self.c,self.f.observed['checkpoint'],'fixture',{})
  value=json.loads(self.f.responses[3]['viewJson']);value['committedRoot']='ff'*64
  self.f.responses[3]['viewJson']=json.dumps(value)


def main(out):
 paths=[B/n for n in ('native_worker_producer_policy_v1.py','advance_same_claim_workers_future_v6.py',
  'advance_same_claim_workers_gc2_v5.py','review_future_paid_pipeline_v1.py')]
 paths += [KEY/'native_key06_primary_authority_v1.py',KEY/'test_native_key06_primary_authority_v1.py',Path(__file__).resolve()]
 pins={str(p):sha(p) for p in paths};graphs=[]
 graph=load(B/'review_future_paid_pipeline_v1.py','key06_graph_utilities')
 with contextlib.ExitStack() as guard:
  for name in ('run','Popen','call','check_call','check_output'):guard.enter_context(patch.object(subprocess,name,denied))
  for name in ('socket','socketpair','create_connection'):guard.enter_context(patch.object(socket,name,denied))
  for name in ('system','popen','kill','fork','forkpty','posix_spawn','posix_spawnp','execv','execve','execvp','execvpe'):
   if hasattr(os,name):guard.enter_context(patch.object(os,name,denied))
  guard.enter_context(patch.object(ctypes,'CDLL',denied));guard.enter_context(patch.object(sys,'dont_write_bytecode',True))
  for family in ('future','gc2'):
   with contextlib.ExitStack() as stack:
    hook=Hook(family,stack,graph)
    case(family+' real worker loads exact verifier and authorizes original four',hook.original_four)
    case(family+' actual included seat zero leaves three current-parent previews',hook.remaining_three)
    case(family+' unknown lifecycle primary holds before native preview',lambda:hook.change(lambda:hook.relabel('unknown-lifecycle')),
     'non-ordinary primary requires its typed native authority')
    case(family+' relabelled ordinary KEY06 holds',lambda:hook.change(lambda:hook.relabel('ordinary-transfer')),
     'non-ordinary primary requires its typed native authority')
    case(family+' opaque lifecycle cannot gain primary authority',lambda:hook.change(lambda:hook.opaque()),
     'non-ordinary primary requires its typed native authority')
    case(family+' opaque native-subnet payload cannot use ordinary exemption',lambda:hook.change(lambda:hook.opaque(True)),
     'non-ordinary primary requires its typed native authority')
    case(family+' four current native preview drift holds',lambda:hook.change(hook.drift_preview),'four native replies differ')
    def source_mismatch():hook.f.pending_change(lambda v:v.update(source=dict(v['source'],blue=101)))
    case(family+' changed retained source cannot become a new primary',lambda:hook.change(source_mismatch),'pending proof belongs to another actual worker context')
    def current_source_mismatch():
     original=hook.original_public
     hook.original_public=lambda c,h:dict(original(c,h),checkpoint=dict(h,blue=h['blue']+1))
    case(family+' current authenticated row transport drift holds',lambda:hook.change(current_source_mismatch),'current authenticated source checkpoint differs')
    def false_daa():
     hook.f.responses=hook.callbacks['native_four'](hook.c,hook.f.observed['checkpoint'],'fixture',{})
     for item in hook.f.responses:item['nowDaa']=True
    case(family+' boolean selected DAA cannot substitute current preview',lambda:hook.change(false_daa),'current native signed KEY06 preview rejected')
    def already_selected():hook.c['actualIncluded'][hook.f.txs[1]['id']]=1
    case(family+' already included KEY06 never reauthorizes',lambda:hook.change(already_selected),'already accepted KEY06 cannot authorize another edge')
    def funding_drift():
     for row in hook.f.observed['nodes']:row['backing']['outpoints'][0]['amount']+=1
    case(family+' real native funding/public UTXO equality remains required',lambda:hook.change(funding_drift),'public/native UTXO rows differ')
    graphs.append({'family':family,'originalTypedCount':len(getattr(hook,'original',{})),
     'remainingPoolIds':list(hook.f.observed['nodes'][0]['pool']),'actualIncluded':hook.c['actualIncluded'],
     'nativePreviewTransportReads':len(hook.preview_calls),'functionGraph':[
      'worker.authorize','base.validate_funding','worker.module exact hash','KEY06.verify',
      'KEY06.retained/replay_commands','worker.native_four with four RPC transports',
      'current authenticated-row transport','worker typed authority/history update']})
 case('all final operational and fixture hashes stable',lambda:need(all(sha(p)==h for p,h in pins.items()),'source changed'))
 case('zero forbidden process/network/native calls',lambda:need(not FORBIDDEN,'forbidden API attempted'))
 report={'schema':'future-key06-worker-function-hook-review-v1','status':'PASS' if all(v['status']=='PASS' for v in RESULTS) else 'FAIL',
  'cases':len(RESULTS),'results':RESULTS,'sourcePins':pins,'graphs':graphs,'forbiddenCalls':FORBIDDEN,
  'actualNativeCalls':0,'actualProcessesLaunched':0,'signatures':0,'submissions':0,'actualClockWrites':0,
  'scope':'Both exact worker authorize implementations invoke the real pinned KEY06 verifier and unchanged funding/wire guards. Retained records and current native outcomes are explicit synthetic file/RPC/proof transports. No real native acceptance inferred.'}
 with out.open('x') as f:json.dump(report,f,sort_keys=True,indent=2);f.write('\n')
 print(json.dumps({'status':report['status'],'cases':len(RESULTS),'out':str(out)}),flush=True)
 if report['status']!='PASS':raise SystemExit(1)

if __name__=='__main__':
 a=argparse.ArgumentParser();a.add_argument('--out',type=Path,required=True);main(a.parse_args().out)
