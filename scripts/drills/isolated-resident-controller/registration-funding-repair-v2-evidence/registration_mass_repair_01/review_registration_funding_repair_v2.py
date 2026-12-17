#!/usr/bin/env python3
"""Offline review of the exact ordinary owner0 funding-repair function graph.

The starting acceptance/owner identities and all four native topup quotes are
retained actual public evidence. Later quote replies, ordinary transaction bytes,
selected-chain histories, UTXOs and registration bundle are explicitly synthetic
native transports. They are not native signatures or acceptance evidence.
The unchanged authenticated runtime snapshot/Bond-collection reader is an
explicit previously-authenticated transport boundary. Current/all_retired,
protected_points, every new repair validator, quote/run control flow, original
acceptance, exact wire codec and registration preflight execute their real code.
Only file/native/process transports are substituted; no repair decision is mocked.
"""
from __future__ import annotations
import argparse, base64, contextlib, copy, ctypes, hashlib, importlib.util, json, os
import socket, subprocess, sys, tempfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

B=Path(__file__).resolve().parent
ROOT=B.parent
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=E.parent/'mac-devnet-short-court-rolling-three'
SOURCE=B/'normal_owner_replacement_v2.py'
RESULTS=[]
FORBIDDEN=[]

def load(path,name):
 spec=importlib.util.spec_from_file_location(name,path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def digest(data):return hashlib.sha256(data).hexdigest()
def sha(path):return digest(Path(path).read_bytes())
def check(value,message):
 if not value:raise AssertionError(message)
def denied(*args,**kwargs):
 FORBIDDEN.append(repr(args)[:120]);raise AssertionError('external native/process/network/key operation denied')
def raw(value):return (json.dumps(value,sort_keys=True,indent=2)+'\n').encode()
def hid(label):return hashlib.blake2b(str(label).encode()).hexdigest()
def case(name,function,error=None):
 caught=None
 try:function();passed=error is None
 except BaseException as exc:caught=repr(exc);passed=error is not None and error in str(exc)
 row=dict(name=name,status='PASS' if passed else 'FAIL',error=caught,expectedError=error)
 RESULTS.append(row);print(json.dumps(row),flush=True)

FP=load(ROOT/'gc2_audit/future_producer_01/review_future_paid_pipeline_v1.py','repair_fixture_files')

def guards(stack):
 for owner,names in ((subprocess,('run','Popen','call','check_call','check_output')),
                     (socket,('socket','create_connection')),
                     (os,('system','popen','kill','killpg','execv','execve','execl','execlp','execvp','execvpe',
                          'spawnl','spawnle','spawnlp','spawnlpe','spawnv','spawnve','spawnvp','spawnvpe')),
                     (ctypes,('CDLL',))):
  for name in names:
   if hasattr(owner,name):stack.enter_context(patch.object(owner,name,denied))

class RegistrationGraph:
 """Public fixture transports with the real repair/source/receipt functions."""
 def __init__(self,tmp,stack):
  self.tmp=Path(tmp);self.stack=stack;self.ev=self.tmp/'evidence';self.ev.mkdir()
  self.fs=FP.Files();self.actual={};self.calls=[];self.process_calls=[];self.pool=[];self.serial=0
  for row in json.loads((B/'SAVED_PUBLIC_SOURCES.json').read_bytes()):
   data=(B/row['saved']).read_bytes();check(digest(data)==row['sha256'],'actual public source changed')
   self.fs.add(row['path'],data=data);self.actual[row['name'] if row['name'] not in self.actual else row['path']]=Path(row['path'])
  for row in json.loads((B/'SAVED_PUBLIC_ADDITIONAL_SOURCES.json').read_bytes()):
   data=Path(row['local']).read_bytes();check(digest(data)==row['sha256'],'actual additional source changed')
   self.fs.add(row['path'],data=data)
  for row in json.loads((B/'saved-public-rejected-plan-blob.json').read_bytes()):
   data=base64.b64decode(row['data']);check(digest(data)==row['sha256'],'actual predecessor changed');self.fs.add(row['path'],data=data)
  self.fs.install(stack)
  stack.enter_context(patch.dict(sys.modules,{
   'misaka_wrpc_json':SimpleNamespace(WsRpc=denied),
   'palw_fleet_pin':SimpleNamespace(observe=denied),
   'same_claim_cohorts':SimpleNamespace(CohortContext=lambda config:self.ctx),
   'collect_retirement_public_aux_v1':SimpleNamespace(current_rows=denied,proof_rows=denied,lease_inventory=denied)}))
  self.orch=load(ROOT/'gc2_audit/future_producer_01/saved_scope_fixture_01/09-same_claim_orchestrator.py','repair_exact_orchestrator')
  self.orch.EV=self.ev
  stack.enter_context(patch.dict(sys.modules,{'same_claim_orchestrator':self.orch}))
  self.pre=load(ROOT/'retirement_wallet_v2/original/retirement_source_preflight.py','repair_exact_preflight')
  stack.enter_context(patch.dict(sys.modules,{'retirement_source_preflight':self.pre}))
  self.helper_path=self.ev/'normal_owner_replacement_v2.py';self.helper_path.write_bytes(SOURCE.read_bytes())
  self.m=load(self.helper_path,'repair_actual_successor')
  self.old=load(B/'actual/04-normal_owner_replacement.py','repair_actual_predecessor')
  stack.enter_context(patch.dict(sys.modules,{'normal_owner_replacement':self.old,'normal_owner_replacement_v2':self.m}))
  self.wire_path=self.ev/'native_worker_wire.py';self.wire_path.write_bytes((ROOT/'gc2_audit/native_worker_wire.py').read_bytes())
  check(sha(self.wire_path)=='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d','wire source changed')
  self.w=load(self.wire_path,'repair_exact_wire')
  self.original_path=E/'continuation-register-v10-01-01-owner-funding-0-accept/accepted.json'
  self.keys_path=E/'continuation-replacement-keys-v10-01/keys.json'
  self.config_path=E/'continuation-replacement-config-v6-02.json'
  self.original=self.m.read(self.original_path);self.keys=self.m.read(self.keys_path)
  self.plan_path=self.ev/'normal-owner-replacement-plan-420p.proposed.json'
  self.plan_path.write_bytes((B/'actual/05-normal-owner-replacement-plan-420p.proposed.json').read_bytes())
  self.plan=self.pre.plan_file(self.plan_path)
  (self.ev/'panel_and_series_funding_plan.json').write_bytes((B/'actual/19-panel_and_series_funding_plan.json').read_bytes())
  self.head=copy.deepcopy(self.original['source']);self.initial_head=copy.deepcopy(self.head)
  self.owner=self.keys['owners'][0];self.original_coin=copy.deepcopy(self.original['observations'][0]['outputs'][0])
  self.coins=copy.deepcopy(self.original['observations'][0]['outputs'])
  self.accepted={self.original['transactionId']:self.original['observations'][0]['acceptingBlock']}
  self.history_overrides={};self.inventory_overrides={};self.quote_overrides={};self.sink_overrides={};self.spent_overrides={}
  self.cal={'epoch':5,'rounds':[{}, {}, {'blue':[5750,5760],'round':hid('original-role-round'),'releaseFromDaa':2957}]}
  self.rows={};self.bonds={};self.details={}
  for i,retired in enumerate(self.keys['retired']):
   native=copy.deepcopy(retired['native']);self.details[retired['bond']]=native
   self.bonds[retired['bond']]=dict(status='retiring',operatorId=native['operatorId'],
       ownerPublicKeySha256=retired['registeredOwnerPublicKeySha256'],collateralSompi=native['collateralSompi'],
       ownerPublicKeyHex=('11'*2592),slashedSompi=native['slashedSompi'])
  for i in range(4):
   self.bonds[hid('preserved-active'+str(i))+':0']=dict(status='active',operatorId=hid('active-operator'+str(i)),
       ownerPublicKeySha256=digest(('active-key'+str(i)).encode()),ownerPublicKeyHex='22'*2592,
       collateralSompi=1,slashedSompi=0)
  for n in range(1,5):
   for name in ('common-fees.json','common-fees-next.json'):
    self.fs.add(F/f'node-{n}/journal'/name,{'entries':[{'outpoint':hid(f'protected-{n}-{name}')+':0'}]})
  self.fs.add(self.pre.FIXTURE,{'transactions':[{'txid':hid(f'rejected-{i}'),
   'transaction':{'inputs':[{'previousOutpoint':{'transactionId':hid(f'rejected-input-{i}'),'index':0}}],
                   'outputs':[{}]}} for i in range(3)]})
  self.extra=None
  graph=self
  class Peer:
   def __init__(self,node):self.node=node
   def call(self,method,args=None):return graph.rpc(self.node,method,args or {})
  class Context:
   path=graph.config_path
   cli=Path('/explicit-offline-native-cli-transport')
   c=graph.m.read(graph.config_path)
   genesis=graph.head['genesis']
   @contextlib.contextmanager
   def peers(self):yield [Peer(n) for n in range(1,5)]
   def snapshot(self,peers,with_rows=False):
    value={'fleet':{'checkpoint':copy.deepcopy(graph.head)},'calendar':copy.deepcopy(graph.cal)}
    return (value,copy.deepcopy(graph.rows)) if with_rows else value
   def query(self,node,*args):return graph.query(node,args)
   def argv(self,node,*args):return [str(self.cli),'--node',str(node),*map(str,args)]
  self.ctx=Context()
  # Explicit existing authenticated Bond-collection transport boundary. The
  # new current/all_retired/source decisions below remain their exact functions.
  for module in (self.m,self.old):
   stack.enter_context(patch.object(module,'read_bonds',lambda peer,head:copy.deepcopy(self.bonds)))
  stack.enter_context(patch.object(self.m,'run_native',self.process_transport))
  stack.enter_context(patch.object(self.m,'secret_input',denied))

 def output(self,label):
  self.serial+=1;return self.ev/f'{self.serial:03d}-{label}'
 def args(self,label,**values):
  return SimpleNamespace(out=str(self.output(label)),keys=str(self.keys_path),
   original_funding_acceptance=str(self.original_path),extra_protected=self.extra,**values)
 def absent(self,point):
  return dict(outpoint=point,present=False,amount=0,scriptVersion=0,scriptHex='',blockDaaScore=0,isCoinbase=False)
 def rpc(self,node,method,args):
  self.calls.append({'node':node,'method':method,'args':copy.deepcopy(args)})
  if method=='getBlockDagInfo':return {'sink':self.sink_overrides.get(node,self.head['block']),'virtualDaaScore':self.head['daa']+1}
  if method=='getMempoolEntries':return {'mempoolEntries':copy.deepcopy(self.pool)}
  if method=='getUtxosByAddresses':
   got=[v for v in self.coins if v['address'] in args['addresses']]
   return {'entries':copy.deepcopy(self.inventory_overrides.get(node,got))}
  if method=='getPalwBondDetail':return {'available':True,'found':True,'viewJson':json.dumps(self.details[args['bond']])}
  if method=='getVirtualChainFromBlock':
   value={'removedChainBlockHashes':[],'addedChainBlockHashes':[self.head['block']],
    'acceptedTransactionIds':[{'acceptingBlockHash':block,'acceptedTransactionIds':[tx]} for tx,block in self.accepted.items()]}
   return copy.deepcopy(self.history_overrides.get(node,value))
  if method=='getPalwAcceptanceReads':
   value={'available':True,'sink':self.head['block'],'reserveBalances':[],
          'outpoints':[self.absent(p) for p in args['outpoints']]}
   return copy.deepcopy(self.spent_overrides.get(node,value))
  raise AssertionError('unreviewed RPC transport '+method)
 def query(self,node,args):
  self.calls.append({'node':node,'nativeQuery':list(map(str,args))})
  def option(name):return args[args.index(name)+1]
  if args[:2]==('wallet','quote-send'):
   payer,recipient=option('--from'),option('--to');amount_text=str(option('--amount'))
   whole,part=amount_text.split('.');amount=int(whole)*100000000+int(part)
   if payer!=recipient and amount==100000000 and self.head==self.initial_head:
    q=copy.deepcopy(json.loads((B/'actual/12-node-1.topup-quote.json').read_bytes()))
   else:
    candidates=sorted([v for v in self.coins if v['address']==payer],key=lambda v:-v['utxoEntry']['amount'])
    used=[];total=0
    for coin in candidates:
     used.append({k:copy.deepcopy(coin[k]) for k in ('outpoint','utxoEntry')});total+=coin['utxoEntry']['amount']
     if total>=amount+250000:break
    q=dict(version=1,purpose='ordinary-wallet-unsigned-send',genesis=self.head['genesis'],
     consensusParamsId=self.head['params'],consensusScheduleId=self.head['schedule'],checkpoint=self.head['block'],
     virtualDaaScore=self.head['daa']+1,**{'from':payer,'to':recipient},amountSompi=amount,maximumFeeSompi=5000000,
     coinbaseOnly=False,inputs=used,feeSompi=250000,changeSompi=total-amount-250000,
     computeMass=37996,transientMass=60624,storageMass=73059,maxBlockMass=500000)
   q=copy.deepcopy(self.quote_overrides.get(node,q));self.m.put(Path(option('--out')),q)
   return dict(ok=True,unsigned=True,withinLimits=True,quote=q,privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)
  if args[:2]==('bond','register-export'):
   owner=next(v for v in self.keys['owners'] if v['publicKeyHex']==option('--owner-pubkey'))
   coin=max([v for v in self.coins if v['address']==owner['address']],key=lambda v:v['utxoEntry']['amount']);u=coin['utxoEntry']
   bundle=dict(schema='misaka.palw.bond-bundle.v1',stage='unsigned',signature='',pubkey=owner['publicKeyHex'],
    collateral=owner['collateralSompi'],payout_payload=owner['addressPayload'],capable_classes=[],operator_possession=True,
    network='devnet-1',ruleset_id=self.head['params'],payer_address=owner['address'],payer_spk=u['scriptPublicKey'],
    funding=dict(txid=coin['outpoint']['transactionId'],index=coin['outpoint']['index'],amount=u['amount'],
                 block_daa_score=u['blockDaaScore'],is_coinbase=False),fee_sompi=250000,sources=self.m.RPCS)
   self.m.put(Path(option('--out')),bundle)
   return dict(funding=self.m.token(coin['outpoint']),fee_sompi=250000,collateral_sompi=owner['collateralSompi'],
               nodes=self.m.RPCS,floor_sompi=1)
  raise AssertionError('unreviewed native query '+str(args[:2]))
 def transaction(self,q,payee_script):
  tx=dict(version=0,inputs=[dict(previousOutpoint=copy.deepcopy(v['outpoint']),signatureScript='ab'*16,
          sequence=0,sigOpCount=1) for v in q['inputs']],
   outputs=[dict(value=q['amountSompi'],scriptPublicKey=payee_script),
            dict(value=q['changeSompi'],scriptPublicKey=q['inputs'][0]['utxoEntry']['scriptPublicKey'])],
   lockTime=0,subnetworkId='00'*20,gas=0,payload='',mass=max(q[k] for k in ('computeMass','transientMass','storageMass')),
   id='01'*64)
  tx['id']=self.w.transaction_id(tx);self.w.encode(tx)
  tx['verboseData']={'transactionId':tx.pop('id')};return tx
 def process_transport(self,ctx,argv,out,seed=None,timeout=180):
  check('wallet' in argv and 'send' in argv and '--quote' in argv and '--key-stdin' in argv,
        'offline process transport accepts only exact ordinary wallet send')
  q=self.m.read(Path(argv[argv.index('--quote')+1]));recipient=next(v for v in self.keys['owners'] if v['address']==q['to'])
  tx=self.transaction(q,self.m.repair_script(recipient));self.pool=[{'is_orphan':False,'transaction':tx}]
  self.process_calls.append(dict(argv=argv,seedPathOnly=str(seed),nativeExecuted=False,syntheticPublicBytes=True))
  return dict(ok=True,dryRun=False,**{'from':q['from'],'to':q['to']},inputs=len(q['inputs']),amountSompi=q['amountSompi'],
              feeSompi=q['feeSompi'],changeSompi=q['changeSompi'],txid=tx['verboseData']['transactionId'])
 def select_pending(self,submitted,label):
  sub=self.m.read(submitted);tx=self.pool[0]['transaction'];check(tx['verboseData']['transactionId']==sub['transactionId'],'fixture pending changed')
  used={self.m.token(v['previousOutpoint']) for v in tx['inputs']}
  self.coins=[v for v in self.coins if self.m.token(v['outpoint']) not in used]
  old=self.head;self.head=copy.deepcopy(old);self.head.update(parent=old['block'],block=hid(label),blue=old['blue']+3,daa=old['daa']+2)
  for index,v in enumerate(sub['expectedOutputs']):
   self.coins.append(dict(address=v['address'],outpoint=dict(transactionId=sub['transactionId'],index=index),
    utxoEntry=dict(amount=v['amount'],scriptPublicKey=v['script'],blockDaaScore=self.head['daa'],isCoinbase=False)))
  self.accepted[sub['transactionId']]=hid(label+'-accepting-block');self.pool=[]
  return self.m.acceptance(self.ctx,sub,str(self.output(label+'-acceptance')))
 def topup(self):
  self.topup_review=Path(self.m.quote_storage_topup(self.ctx,self.plan,self.args('topup-quote'))['path'])
  self.m.run_transfer(self.ctx,self.plan,SimpleNamespace(review=str(self.topup_review),out=str(self.output('topup-prepare')),execute=False))
  self.topup_submitted=Path(self.m.run_transfer(self.ctx,self.plan,SimpleNamespace(review=str(self.topup_review),out=str(self.output('topup-send')),execute=True))['path'])
  self.topup_acceptance=self.select_pending(self.topup_submitted,'synthetic-topup-three-children')
  return self.topup_acceptance
 def consolidate(self,accept=True):
  if not hasattr(self,'topup_acceptance'):self.topup()
  self.consolidation_review=Path(self.m.quote_consolidation(self.ctx,self.plan,
      self.args('consolidation-quote',topup_acceptance=str(self.topup_acceptance)))['path'])
  self.m.run_consolidation(self.ctx,self.plan,SimpleNamespace(review=str(self.consolidation_review),out=str(self.output('consolidation-prepare')),execute=False))
  self.consolidation_submitted=Path(self.m.run_consolidation(self.ctx,self.plan,
      SimpleNamespace(review=str(self.consolidation_review),out=str(self.output('consolidation-send')),execute=True))['path'])
  self.consolidation_pending_head=copy.deepcopy(self.head)
  if accept:self.consolidation_acceptance=self.select_pending(self.consolidation_submitted,'synthetic-consolidation-three-children')
  return self.consolidation_submitted
 def finish(self):
  if not hasattr(self,'consolidation_acceptance'):self.consolidate()
  self.funding_repair=Path(self.m.finish_funding_repair(self.ctx,self.plan,
   self.args('funding-repair',topup_acceptance=str(self.topup_acceptance),consolidation_acceptance=str(self.consolidation_acceptance)))['path'])
  return self.funding_repair
 def register_review(self):
  if not hasattr(self,'funding_repair'):self.finish()
  self.registration_review=Path(self.m.quote_register(self.ctx,self.plan,SimpleNamespace(out=str(self.output('registration-quote')),
   keys=str(self.keys_path),owner=0,funding_acceptance=str(self.original_path),funding_repair=str(self.funding_repair)))['path'])
  prepared=self.m.run_register(self.ctx,self.plan,SimpleNamespace(out=str(self.output('registration-prepare')),
       review=str(self.registration_review),execute=False))
  check(prepared['state']=='prepared-only','registration preparation invoked native signing')
  return self.registration_review

def main():
 parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--out',required=True);args=parser.parse_args()
 out=Path(args.out).resolve();check(not out.exists(),'new report required')
 before=sha(SOURCE)
 with contextlib.ExitStack() as stack, tempfile.TemporaryDirectory(prefix='registration-repair-') as tmp:
  guards(stack);g=RegistrationGraph(tmp,stack);m=g.m
  case('retained exact four native topup quotes pass standard480k and old fee5m',lambda:[m.repair_quote(
   json.loads((B/'actual'/name).read_bytes()),g.head,*m.treasury(g.plan)[:1],g.owner['address'],m.treasury(g.plan)[1],100000000,
   [{k:g.original['observations'][0]['outputs'][1][k] for k in ('outpoint','utxoEntry')}])
   for name in ('12-node-1.topup-quote.json','06-node-2.topup-quote.json','08-node-3.topup-quote.json','11-node-4.topup-quote.json')])
  case('actual source5698 leaves final16 reserve for all12 operations',lambda:check(m.repair_reserve(g.head,12)['projectedLastSourcePlusReserve']==5747,'reserve arithmetic'))
  case('actual original funding receipt and unchanged key/runtime refs replay',lambda:m.repair_original(g.ctx,g.plan,g.keys_path,g.original_path))
  case('real topup quote/run/pending/original acceptance graph',g.topup)
  case('real consolidation quote/run exact2input/pending/original acceptance graph',g.consolidate)
  case('real finish and typed repair stored source/history/wire proof replay',lambda:m.load_funding_repair(g.ctx,g.plan,g.keys_path,g.original_path,g.finish()))
  case('real original registration quote and prepared-only run use repaired source',g.register_review)
  if hasattr(g,'funding_repair'):
   repair=m.read(g.funding_repair);review=m.read(g.registration_review)
   case('original acceptance remains exact and is never relabeled',lambda:check(m.ref(g.original_path)['sha256']=='ccfd872e9208867b2ce8bdc0b942694ff5dbf7f4c14e40b4a0eef4444e9fd439'
        and review['fundingAcceptance']==m.ref(g.original_path) and review['fundingRepair']==m.ref(g.funding_repair),'original lineage'))
   case('C+50m source and >=50m ordinary change remain separate from old5m fee cap',lambda:check(
     repair['repairedFunding']['utxoEntry']['amount']==g.owner['collateralSompi']+50000000
     and repair['ordinaryChange']['utxoEntry']['amount']==54750000 and review['changeSompi']==49750000
     and review['maximumFeeSompi']==5000000,'float or fee changed'))
   case('synthetic graph sends exactly2 ordinary transports and no registration signing',lambda:check(len(g.process_calls)==2,'unexpected native invocation'))
  quote=json.loads((B/'actual/12-node-1.topup-quote.json').read_bytes());qh=copy.deepcopy(g.initial_head)
  def quote_bad(key,value,error):
   v=copy.deepcopy(quote);v[key]=value
   case('quote rejects '+key+' '+repr(value)[:50],lambda:m.repair_quote(v,qh,quote['from'],quote['to'],quote['inputs'][0]['utxoEntry']['scriptPublicKey'],100000000),error)
  for key,value,error in [('computeMass',480001,'standard mass cap'),('transientMass',480001,'standard mass cap'),
   ('storageMass',480001,'standard mass cap'),('storageMass',True,'standard mass cap'),('storageMass',-1,'standard mass cap'),
   ('feeSompi',5000001,'standard mass cap'),('feeSompi',True,'standard mass cap'),('virtualDaaScore',False,'standard mass cap'),
   ('maxBlockMass',480000,'standard mass cap'),('version',True,'source/owner/amount'),('amountSompi',100000001,'source/owner/amount'),
   ('maximumFeeSompi',5000001,'source/owner/amount'),('coinbaseOnly',True,'source/owner/amount'),
   ('checkpoint',hid('wrong-parent'),'source/owner/amount'),('changeSompi',quote['changeSompi']+1,'conservation'),
   ('unknownField',1,'schema differs')]:quote_bad(key,value,error)
  for label,mutate,error in [
   ('coinbase input',lambda v:v['inputs'][0]['utxoEntry'].__setitem__('isCoinbase',True),'ordinary owner money'),
   ('boolean input index',lambda v:v['inputs'][0]['outpoint'].__setitem__('index',True),'invalid outpoint'),
   ('different payer script',lambda v:v['inputs'][0]['utxoEntry'].__setitem__('scriptPublicKey','0000'),'ordinary owner money'),
   ('duplicate inputs',lambda v:v['inputs'].append(copy.deepcopy(v['inputs'][0])),'conservation'),
   ('third input',lambda v:v['inputs'].extend(copy.deepcopy(v['inputs'])*2),'exactly two')]:
   v=copy.deepcopy(quote);mutate(v);case(label,lambda v=v:m.repair_quote(v,qh,quote['from'],quote['to'],quote['inputs'][0]['utxoEntry']['scriptPublicKey'],100000000),error)
  for blue,daa,count in [(5701,2848,12),(5698,2957,12),(5734,2848,10)]:
   h=dict(qh,blue=blue,daa=daa);case(f'full reserve refuses {blue}/{daa}/{count}',lambda h=h,count=count:m.repair_reserve(h,count),'does not fit')
  case('remaining operation count cannot be weakened to9',lambda:m.repair_reserve(qh,9),'exact remaining')
  if hasattr(g,'funding_repair'):
   base=m.read(g.funding_repair)
   alterations=[('producer',lambda v:v['receiptProducer'].__setitem__('sha256','00'*32),'unrecognized'),
    ('old source relabeled',lambda v:v.__setitem__('originalFunding',v['repairedFunding']),'relabels'),
    ('old receipt rewritten',lambda v:v.__setitem__('originalReceiptRewritten',True),'unrecognized'),
    ('old input not spent',lambda v:v['actualSpentReads'][0]['outpoints'][0].__setitem__('present',True),'both consumed'),
    ('spent peer missing',lambda v:v['actualSpentReads'].pop(),'four retained'),
    ('reserve weakened',lambda v:v['sourceReview']['reserve'].__setitem__('remainingOperations',9),'source/reserve'),
    ('owner inventory substituted',lambda v:v['sourceReview']['nativeInventories'][0].pop(),'source/reserve'),
    ('historical accepting block changed',lambda v:v['selectedHistories'][0]['histories'][0]['acceptedTransactionIds'][0].__setitem__('acceptingBlockHash',hid('other')),'unique selected'),
    ('maximum fee raised',lambda v:v.__setitem__('maximumFeePerTransactionSompi',5000001),'relabels')]
   for label,mutate,error in alterations:
    v=copy.deepcopy(base);mutate(v);p=m.put(g.output('bad-repair')/'repair.json',v)
    case(label,lambda p=p:m.load_funding_repair(g.ctx,g.plan,g.keys_path,g.original_path,p),error)
   old=copy.deepcopy(g.head);g.head['block']=hid('moved-after-repair')
   case('registration rejects moved repaired source before native export',lambda:g.register_review(),'source moved')
   g.head=old
   def source_review():
    with g.ctx.peers() as peers:return m.repair_source(g.ctx,peers,g.plan,g.owner,
       m.read(g.consolidation_acceptance)['observations'][0]['outputs'],10,g.extra)
   case('current exact2 output inventory and original8/4 lifecycle source replay',source_review)
   g.inventory_overrides[4]=[]
   case('one peer missing repaired output holds',source_review,'owner inventory differs');g.inventory_overrides.clear()
   first=next(iter(g.bonds));status=g.bonds[first]['status'];g.bonds[first]['status']='active'
   case('one original Bond no longer Retiring holds',source_review,'eligibility has not retired');g.bonds[first]['status']=status
   active=next(k for k,v in g.bonds.items() if v['status']=='active');old_key=g.bonds[active]['ownerPublicKeySha256']
   g.bonds[active]['ownerPublicKeySha256']=g.owner['publicKeySha256']
   case('owner0 already permanently registered holds',source_review,'owner0 still unregistered');g.bonds[active]['ownerPublicKeySha256']=old_key
   g.bonds[hid('unexpected-active')+':0']=copy.deepcopy(g.bonds[active])
   case('fifth Active before repair holds',source_review,'preserved4 Active');del g.bonds[hid('unexpected-active')+':0']
   g.pool=[{'is_orphan':False,'transaction':{}}]
   case('unrelated pending carrier holds before quote or signing',source_review,'empty four-node');g.pool=[]
   g.sink_overrides[3]=hid('moved-one-node')
   case('one peer selected-parent drift holds',source_review,'source moved');g.sink_overrides.clear()
   extra=m.put(g.output('protected')/'inputs.json',dict(schema='same-claim-additional-protected-inputs-v1',
       outpoints=[m.token(base['repairedFunding']['outpoint'])]));g.extra=str(extra)
   case('newly protected repaired source cannot be spent',source_review,'protected or nonordinary');g.extra=None
   g.history_overrides[4]={'removedChainBlockHashes':[hid('removed-original')],'addedChainBlockHashes':[],
                          'acceptedTransactionIds':[]}
   def history_review():
    with g.ctx.peers() as peers:return m.repair_history(peers,g.head,[g.original])
   case('original selected source removed on one peer holds',history_review,'unique selected acceptance');g.history_overrides.clear()
   # Exercise all three remaining ordinary funding branches, with actual helper
   # decisions and explicitly synthetic native quote/send/accept transports.
   for number in (1,2,3):
    def remaining_owner(number=number):
     review_path=Path(m.quote_transfer(g.ctx,g.plan,SimpleNamespace(out=str(g.output(f'owner{number}-quote')),
        retire_order=None,keys=str(g.keys_path),owner=number,extra_protected=None))['path'])
     review=m.read(review_path);owner=g.keys['owners'][number]
     check(review['purpose']['amountSompi']==owner['collateralSompi']+100000000
       and review['purpose']['returnableRegistrationFloatSompi']==100000000
       and review['purpose']['maximumFeeSompi']==5000000,'remaining owner float/fee conflated')
     sub=Path(m.run_transfer(g.ctx,g.plan,SimpleNamespace(out=str(g.output(f'owner{number}-send')),
          review=str(review_path),execute=True))['path'])
     accepted=g.select_pending(sub,f'owner{number}-synthetic-funding-three-children')
     registration=Path(m.quote_register(g.ctx,g.plan,SimpleNamespace(out=str(g.output(f'owner{number}-register-quote')),
        keys=str(g.keys_path),owner=number,funding_acceptance=str(accepted),funding_repair=None))['path'])
     check(m.read(registration)['changeSompi']==99750000,'remaining registration float was lost')
     m.run_register(g.ctx,g.plan,SimpleNamespace(out=str(g.output(f'owner{number}-register-prepare')),
                    review=str(registration),execute=False))
    case(f'owner{number} real funding/acceptance/register graph preserves C+100m and fee5m',remaining_owner)
   case('owner0 cannot receive a second initial funding through new owner branch',lambda:m.quote_transfer(g.ctx,g.plan,
     SimpleNamespace(out=str(g.output('owner0-refund-rejected')),retire_order=None,keys=str(g.keys_path),owner=0,
                     extra_protected=None)),'owner0 initial funding already exists')
  case('all inherited sign/accept/key decision bodies remain unchanged',lambda:check_unchanged())
  report=dict(schema='offline-registration-funding-repair-review-v1',status='PASS' if all(v['status']=='PASS' for v in RESULTS) and not FORBIDDEN else 'FAIL',
   source={'path':str(SOURCE),'sha256':before},tests={'path':str(Path(__file__).resolve()),'sha256':sha(__file__)},
   checks=RESULTS,passed=sum(v['status']=='PASS' for v in RESULTS),total=len(RESULTS),forbiddenCalls=FORBIDDEN,
   actualInputs=[{'path':str(B/r['saved']),'sha256':r['sha256']} for r in json.loads((B/'SAVED_PUBLIC_SOURCES.json').read_bytes())],
   transportBoundaries=['exact actual starting acceptance/keys/native topup quotes','previously authenticated runtime snapshot and Bond collection',
    'explicit synthetic later quote, signed-byte and process responses (no real key/signature)','synthetic selected history and UTXO/native registration bundle'],
   actualNativeAdmissionProved=False,nativeExecutions=0,realSignatures=0,realSubmissions=0,clockWrites=0)
 check(sha(SOURCE)==before,'source changed during offline test');out.parent.mkdir(parents=True,exist_ok=True);out.write_bytes(raw(report))
 print(json.dumps({'status':report['status'],'passed':report['passed'],'total':report['total'],'out':str(out),'sha256':sha(out)}))
 raise SystemExit(0 if report['status']=='PASS' else 1)

def check_unchanged():
 import ast
 a=ast.parse((B/'actual/04-normal_owner_replacement.py').read_text());b=ast.parse(SOURCE.read_text())
 for name in ('run_register','acceptance','run_native','secret_input','run_capability','quote_capability','load_keys','current','all_retired'):
  pick=lambda tree:next(v for v in tree.body if isinstance(v,ast.FunctionDef) and v.name==name)
  check(ast.dump(pick(a),include_attributes=False)==ast.dump(pick(b),include_attributes=False),'unchanged inherited body '+name)

if __name__=='__main__':main()
