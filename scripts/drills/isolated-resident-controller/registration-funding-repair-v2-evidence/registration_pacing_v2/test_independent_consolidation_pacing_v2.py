#!/usr/bin/env python3
"""Run exact pacing2 prepare through the real repair fixture functions.

File/public-record, native snapshot/Bond collection, RPC and earlier wallet-send
responses use the explicitly scoped RegistrationGraph transports. The actual
lazy module import, repair lineage/wire/history functions and prepare branch are
not replaced. No native calls or signatures occur.
"""
from __future__ import annotations
import argparse, ast, contextlib, copy, hashlib, importlib.util, json, tempfile
from pathlib import Path
from unittest.mock import patch

B=Path(__file__).resolve().parent
ROOT=B.parent
SOURCE=B/'prepare_replacement_pacing_plan_v2.py'
ORIGINAL=B/'prepare_replacement_pacing_plan.original.py.txt'
REPAIR=ROOT/'registration_mass_repair_01/normal_owner_replacement_v2.py'
FIXTURE=ROOT/'registration_mass_repair_01/review_registration_funding_repair_v2.py'
CURRENT=B/'actual-current-runtime-e465.json'
REPAIR_SHA='e7c4a4582d2a67f8df29091cca19fabd97f20c7a9a21a54a6f6e6952def0a0c5'

def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def load(path,name):
 spec=importlib.util.spec_from_file_location(name,path);value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value);return value
def need(ok,why):
 if not ok:raise AssertionError(why)

def legacy_ast():
 original=ast.parse(ORIGINAL.read_text());latest=ast.parse(SOURCE.read_text())
 pick=lambda tree,name:next(n for n in tree.body if isinstance(n,ast.FunctionDef) and n.name==name)
 before=pick(original,'prepare');after=copy.deepcopy(pick(latest,'prepare'))
 native=next(n for n in before.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='native' for t in n.targets))
 value=next(n for n in after.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='native_value' for t in n.targets))
 need(ast.dump(value.value)==ast.dump(native.value.args[0].args[1]),'legacy native source fields changed')
 class Reverse(ast.NodeTransformer):
  def visit_Assign(self,node):
   names={t.id for t in node.targets if isinstance(t,ast.Name)}
   if names in ({'consolidation'},{'native_value'}):return None
   if names=={'native'}:return copy.deepcopy(native)
   return self.generic_visit(node)
  def visit_If(self,node):
   if ast.dump(node.test)==ast.dump(ast.parse('consolidation is not None',mode='eval').body):return None
   if ast.dump(node.test)==ast.dump(ast.parse('kind=="same-claim-owner0-consolidation-submitted-v1"',mode='eval').body):
    return [self.visit(n) for n in node.orelse]
   return self.generic_visit(node)
 need(ast.dump(before)==ast.dump(Reverse().visit(after)),'legacy prepare decision changed')
 need(ast.dump(pick(original,'main'))==ast.dump(pick(latest,'main')),'legacy CLI changed')

def main():
 p=argparse.ArgumentParser();p.add_argument('--source-sha256',required=True);p.add_argument('--out',type=Path,required=True);a=p.parse_args()
 need(sha(SOURCE)==a.source_sha256 and sha(REPAIR)==REPAIR_SHA,'frozen source pin differs')
 paths=[SOURCE,ORIGINAL,REPAIR,FIXTURE,CURRENT,Path(__file__).resolve(),
  ROOT/'registration_mass_repair_01/SAVED_PUBLIC_SOURCES.json',ROOT/'registration_mass_repair_01/SAVED_PUBLIC_ADDITIONAL_SOURCES.json']
 pins={str(path):sha(path) for path in paths};results=[];facts={}
 def case(name,fn,reject=None):
  error=None
  try:fn();ok=not reject
  except BaseException as e:error=repr(e);ok=reject is not None and isinstance(e,RuntimeError) and reject in str(e)
  results.append({'name':name,'pass':ok,'error':error,'expectedRuntimeRejection':reject})
 G=load(FIXTURE,'independent_exact_registration_fixture')
 with contextlib.ExitStack() as stack, tempfile.TemporaryDirectory(prefix='independent-consolidation-pacing-') as tmp:
  G.guards(stack);g=G.RegistrationGraph(Path(tmp).resolve(),stack)
  need(sha(CURRENT)=='e465cc7f125721368f251da5cdefd1262b0ea4695bcda3250023a0de199e31eb'
   and g.ctx.c['runtimeContext']['sha256']==sha(CURRENT),'actual retained current runtime fixture changed')
  g.fs.add(g.ctx.c['runtimeContext']['path'],data=CURRENT.read_bytes())
  g.consolidate(accept=False)
  m=load(SOURCE,'independent_exact_consolidation_pacing')
  need(m.REPAIR_HELPER==g.helper_path and m.REPAIR_HELPER_SHA==REPAIR_SHA,'exact runtime helper binding missing')
  scope=g.m.put(g.ev/'explicit-worker-scope-transport.json',{'explicitUnsignedPlannerScopeReferenceOnly':True})
  sub=g.m.read(g.consolidation_submitted);before_process=len(g.process_calls)
  loaded=[];real_module=importlib.util.module_from_spec
  def module(spec):
   value=real_module(spec);loaded.append((spec.origin,value));return value
  def call(submitted=None,worker=True,label='prepare'):
   return m.prepare(g.ctx.path,submitted or g.consolidation_submitted,g.output(label),scope if worker else None)
  def positive():
   count=len(g.calls)
   with patch.object(importlib.util,'module_from_spec',module):reference=call()
   plan=g.m.read(g.m.check_ref(reference));evidence=g.m.read(g.m.check_ref(plan['boundsEvidence'][1]))
   q=g.m.read(g.m.check_ref(g.m.read(g.consolidation_review)['quote']))
   need(plan['schema']=='same-claim-native-worker-advance-plan-v1' and plan['children']==16 and plan['minimumChildren']==3,
    'native worker proof interval changed')
   need(plan['beforeBlue']==5750 and plan['beforeDaa']==2957 and plan['maxWallSeconds']==600,'original native bounds changed')
   need(plan['parent']=={k:g.head[k] for k in ('block','blue','daa')},'actual selected parent differs')
   tx=plan['transactions'][0]
   need(len(plan['transactions'])==1 and tx['txid']==sub['transactionId'] and tx['kind']=='replacement-consolidation'
    and tx['feeSompi']==q['feeSompi'],'typed exact ordinary consolidation intent differs')
   need({'path':str(g.helper_path),'sha256':REPAIR_SHA} in tx['publicEvidence'],'actual helper ref omitted')
   auth=evidence['consolidationAuthority']
   need(auth['helper']=={'path':str(g.helper_path),'sha256':REPAIR_SHA} and auth['pendingProof']['transactionId']==sub['transactionId'],
    'typed pending commitment missing')
   need(len(auth['selectedHistories'])==2 and all(len(v['histories'])==4 for v in auth['selectedHistories']),
    'four-peer original/topup history missing')
   need(sum(v.get('method')=='getVirtualChainFromBlock' for v in g.calls[count:])==8,'real native history function did not query all four peers')
   owners=[value for origin,value in loaded if origin==str(g.helper_path)]
   need(len(owners)==1 and owners[0] is not g.m and Path(owners[0].__file__)==g.helper_path
    and sha(owners[0].__file__)==REPAIR_SHA,'lazy loader substituted another helper object')
   facts.update(actualLazyHelperFile=str(g.helper_path),actualLazyHelperSha256=REPAIR_SHA,
    actualPrepareSourceSha256=sha(SOURCE),children=plan['children'],minimumChildren=plan['minimumChildren'],
    feeSompi=tx['feeSompi'],newNativeOperations=0)
  case('exact lazy helper -> full repair proof -> four histories -> worker plan',positive)
  case('ordinary3-child branch remains finite',lambda:need(g.m.read(g.m.check_ref(call(worker=False)))['children']==3,'ordinary interval'))
  def bad_submission(name,change):
   value=copy.deepcopy(sub);change(value);path=g.m.put(g.output(name)/'submitted.json',value);return lambda:call(path)
  for label,change in (
   ('changed submitted parent',lambda v:v['source'].update(block=G.hid('wrong-submitted-parent'))),
   ('unknown receipt producer',lambda v:v['receiptProducer'].update(path=str(g.ev/'unknown-producer.py'))),
   ('wrong original acceptance',lambda v:v.update(originalFundingAcceptance=v['topupAcceptance'])),
   ('wrong owner',lambda v:v.update(owner=1)),
   ('boolean owner',lambda v:v.update(owner=False)),
   ('changed output amount',lambda v:v['expectedOutputs'][0].update(amount=v['expectedOutputs'][0]['amount']+1)),
   ('unknown submitted schema',lambda v:v.update(schema='unknown-replacement-submitted'))):
   expected=('consolidation submitted output contract differs' if label=='changed output amount' else
    'unknown replacement carrier' if label=='unknown submitted schema' else 'exact consolidation producer/source/owner lineage required')
   case(label,bad_submission(label.replace(' ','-'),change),expected)
  def bad_pending():
   value=copy.deepcopy(sub);rows=g.m.read(g.m.check_ref(value['pending']))
   rows[0]['transaction']['outputs'][0]['value']+=1
   value['pending']=g.m.ref(g.m.put(g.output('changed-pending')/'pending.json',rows))
   return call(g.m.put(g.output('changed-pending-sub')/'submitted.json',value))
  case('changed retained signed pending body fails real wire commitment',bad_pending,'retained repair pending ID/inputs/outputs differ')
  saved_head=copy.deepcopy(g.head);saved_pool=copy.deepcopy(g.pool)
  def moved_source():
   try:g.head['block']=G.hid('different-current-parent');return call()
   finally:g.head=copy.deepcopy(saved_head)
  case('actual selected source moved',moved_source,'source changed after submission')
  def pool_change():
   try:g.pool[0]['transaction']['outputs'][0]['value']+=1;return call()
   finally:g.pool=copy.deepcopy(saved_pool)
  case('current four-peer body changed after retained commitment',pool_change,'saved exact ordinary carrier absent or changed')
  def missing_pool():
   try:g.pool=[];return call()
   finally:g.pool=copy.deepcopy(saved_pool)
  case('signed primary missing from current pool',missing_pool,'saved exact ordinary carrier absent or changed')
  def wrong_history():
   g.history_overrides[3]={'removedChainBlockHashes':['x'],'acceptedTransactionIds':[]}
   try:return call()
   finally:g.history_overrides.clear()
  case('one peer original selected history removed',wrong_history,'repair source transfer lacks its original unique selected acceptance')
  def changed_helper():
   data=g.helper_path.read_bytes()
   try:g.helper_path.write_bytes(data+b'\n# changed fixture source\n');return call()
   finally:g.helper_path.write_bytes(data)
  case('changed actual helper fails pin before lazy execution',changed_helper,'pinned public artifact changed')
  def legacy_topup():
   head=copy.deepcopy(g.head);pool=copy.deepcopy(g.pool);accepted=copy.deepcopy(g.accepted)
   try:
    value=g.m.read(g.topup_submitted);g.head=copy.deepcopy(value['source'])
    pending=g.m.read(g.m.check_ref(value['pending']))
    g.pool=[{'is_orphan':False,'transaction':copy.deepcopy(pending[0]['transaction'])}]
    g.accepted={g.original['transactionId']:g.original['observations'][0]['acceptingBlock']}
    reference=call(g.topup_submitted,worker=False,label='legacy-topup');value=g.m.read(g.m.check_ref(reference))
    need(value['transactions'][0]['kind']=='replacement-funding' and value['children']==3,'legacy transfer branch changed')
    need('consolidationAuthority' not in g.m.read(g.m.check_ref(value['boundsEvidence'][1])),'legacy proof relabelled repair')
   finally:g.head=head;g.pool=pool;g.accepted=accepted
  case('canonical topup still uses original ordinary-transfer branch',legacy_topup)
  case('all four legacy branches and original bounds are AST-identical',legacy_ast)
  case('prepare never invokes a wallet process or signature',lambda:need(len(g.process_calls)==before_process==2,'unexpected process transport'))
 report={'schema':'independent-consolidation-pacing-function-graph-v1','inputs':pins,
  'results':results,'tests':len(results),'passed':sum(v['pass'] for v in results),'failed':sum(not v['pass'] for v in results),
  'facts':facts,'forbiddenCalls':G.FORBIDDEN,'inputsUnchanged':all(sha(path)==value for path,value in pins.items()),
  'nativeExecutions':0,'signaturesCreated':0,'submissions':0,
  'scope':'Exact real lazy import/repair lineage/wire/history/prepare. Earlier topup/consolidation process and current native state are explicit RegistrationGraph transports; no real native admission claim.'}
 with a.out.open('x') as f:json.dump(report,f,indent=2,sort_keys=True);f.write('\n')
 print(json.dumps({k:report[k] for k in ('tests','passed','failed','forbiddenCalls','inputsUnchanged')},sort_keys=True))
 if report['failed']:print(json.dumps([v for v in results if not v['pass']],indent=2))
 raise SystemExit(0 if not report['failed'] and not G.FORBIDDEN and report['inputsUnchanged'] else 1)

if __name__=='__main__':main()
