#!/usr/bin/env python3
"""First Gen6 planner boundaries, with no native/RPC/signing execution.

The original nineteen exact mempool-loop cases are retained. New cases exercise
the first-path discriminator against explicit public receipt-shaped fixtures.
The trusted v6 current-context result is an observation fixture here; its full
history authentication remains in the exact pinned production reader and is
not claimed by this suite. The native signed authority has its separate58 tests.
"""
from __future__ import annotations
import argparse,ast,copy,hashlib,importlib.util,io,json,os,socket,subprocess,sys,tempfile,unittest
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
B=Path(__file__).resolve().parent;ROOT=B.parents[1]
MAIN=B/'prepare_native_key06_plan_v2.py';BASE=B/'prepare_native_key06_plan_base_v1.py'
LEGACY=ROOT/'gc2_audit/restart_same_claim_cohort_locks_v6.py'
TAIL=B.parent/'source/prepare_key06_tail_funding_v1.py'
SHAPE=B.parent/'key06_planner_v2_draft/test_key06_native_mempool_shape_v2.py'
AUTHORITY=B.parent/'key06_primary_authority_03/native_key06_primary_authority_v1.py'
DENIED=[]
def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def load(path,name):
 spec=importlib.util.spec_from_file_location(name,path);module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
def denied(name):
 def reject(*args,**kwargs):DENIED.append(name);raise AssertionError('forbidden external operation: '+name)
 return reject

class FirstGen6Tests(unittest.TestCase):
 def setUp(self):
  self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name).resolve()
  self.m=load(MAIN,'first_gen6_boundary');self.m.E=self.root/'E';self.m.E.mkdir()
  for name,path in (('restart_same_claim_cohort_locks_v6.py',LEGACY),('prepare_key06_tail_funding_v1.py',TAIL)):
   (self.m.E/name).write_bytes(path.read_bytes());self.assertEqual(sha(path),self.m.PINS[name])
  self.legacy={'path':str(self.m.E/LEGACY.name),'sha256':sha(LEGACY)}
  self.tail={'path':str(self.m.E/TAIL.name),'sha256':sha(TAIL)}
  self.genesis='11'*64;self.assignment='22'*64
  self.cli=self.m.E/'explicit-public-cli-reference';self.cli.write_bytes(b'Not executable. No native calls.\n')
  self.initial=self.write('origin.json',{'schema':'explicit-runtime-observation-fixture'})
  self.runtime=self.write('current.json',{'schema':'explicit-current-runtime-observation-fixture'})
  self.m.FIRST_OWNER_RECOVERY=self.initial
  self.initial_config={'schema':'same-claim-cohort-config-v1','runtimeContext':self.initial,'genesis':self.genesis,'capacity':None}
  self.config_ref=self.write('original-cohort.json',self.initial_config)
  self.plan={'schema':'same-claim-ordinary-fee-coin-plan-v1','kind':'cohort','number':6,'physicalCoinCount':61,
   'runtimeHelper':self.legacy,'initialRuntimeContext':self.initial,'initialContext':self.config_ref}
  plan_ref=self.write('physical-plan.json',self.plan);self.m.FIRST_PHYSICAL_PLAN=plan_ref
  self.physical={'schema':'same-claim-physical-fee-coins-v1','kind':'cohort','number':6,'plan':plan_ref,
   'genesis':self.genesis,'allFourNativeSelectedAcceptance':True}
  physical_ref=self.write('physical.json',self.physical);self.m.FIRST_PHYSICAL=physical_ref
  self.candidate={'commit':'a614342e3e1f9f6b894407ab6ae8c76de5f4040a','manifest':self.write('manifest.json',{'explicitPublicSource':True})}
  self.candidate_ref=self.write('candidate.json',self.candidate)
  self.scope={'candidate':self.candidate_ref,'runtimeContext':self.runtime,'calendar':{'epoch':5,'selectedSuccessor':{'assignment':self.assignment}}}
  self.funding={'generation':6,'assignment':self.assignment}
  self.review={'helper':self.tail,'runtimeHelper':self.legacy,'runtimeContext':self.runtime,
   'selectedSuccessor':{'assignment':self.assignment},'physical':physical_ref,'physicalPlan':plan_ref}
  self.ctx=SimpleNamespace(capacity=None,c={'capacity':None,'runtimeContext':self.runtime},genesis=self.genesis,cli=self.cli)
  self.current={'contextRef':self.runtime,'installedCapacity':None,'contextKind':'protected-additions',
   'initialOwnerRecovery':self.initial,'candidate':self.candidate_ref,'candidateValue':self.candidate,
   'cliBinary':self.m.ref(self.cli),'observed':{'checkpoint':{'genesis':self.genesis}}}
  self.owner_calls=[]
  def current_context(reference):
   self.owner_calls.append(reference);self.assertEqual(reference,self.runtime);return copy.deepcopy(self.current)
  def module(name,label):
   self.assertEqual(name,LEGACY.name);self.assertEqual(label,'first_gen6_actual_v6_owner')
   # Preserve the same exact file reference check performed before real import.
   self.m.checked({'path':str(self.m.E/name),'sha256':self.m.PINS[name]})
   return SimpleNamespace(current_context=current_context)
  self.m.module=module
 def write(self,name,value):
  path=self.m.E/name;path.write_text(json.dumps(value,sort_keys=True)+'\n');return self.m.ref(path)
 def sync_physical(self):
  self.m.FIRST_PHYSICAL=self.write('physical.json',self.physical);self.review['physical']=self.m.FIRST_PHYSICAL
 def sync_plan(self):
  self.m.FIRST_PHYSICAL_PLAN=self.write('physical-plan.json',self.plan);self.review['physicalPlan']=self.m.FIRST_PHYSICAL_PLAN
  self.physical['plan']=self.m.FIRST_PHYSICAL_PLAN;self.sync_physical()
 def call(self):return self.m.first_gen6_runtime(self.ctx,self.scope,self.funding,self.review,self.candidate)
 def test_actual_original_source_shape_and_exact_v6_reader_dispatch(self):
  result=self.call();self.assertEqual(self.owner_calls,[self.runtime]);self.assertEqual(result['runtimeHelper'],self.legacy)
  self.assertEqual((result['sourceGeneration'],result['successorGeneration']),(5,6));self.assertIsNone(result['installedCapacity'])
  self.assertFalse(result['selectedAcceptanceVerified']);self.assertEqual(result['physical'],self.m.FIRST_PHYSICAL)
 def test_supported_v6_descendant_kinds_preserve_origin(self):
  for kind in ('initial-owner-recovery','fee-only','protected-additions','same-profile-reopen'):
   self.current['contextKind']=kind;self.assertEqual(self.call()['currentContextKind'],kind)
 def test_capacity_reference_in_configuration_is_rejected_before_runtime(self):
  self.ctx.c['capacity']=self.initial
  with self.assertRaisesRegex(RuntimeError,'adopted-capacity'):self.call()
  self.assertEqual(self.owner_calls,[])
 def test_capacity_object_even_without_config_reference_is_rejected(self):
  self.ctx.capacity=self.cli
  with self.assertRaisesRegex(RuntimeError,'adopted-capacity'):self.call()
 def test_false_is_not_absent_capacity(self):
  self.ctx.c['capacity']=False
  with self.assertRaisesRegex(RuntimeError,'adopted-capacity'):self.call()
 def test_actual_installed_capacity_cannot_use_first_path(self):
  self.current['installedCapacity']=self.initial
  with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 descendant'):self.call()
 def test_gc2_installation_is_not_a_first_path_context(self):
  self.current['gc2Installation']={'stage':self.initial}
  with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 descendant'):self.call()
 def test_unknown_or_capacity_context_kind_is_rejected(self):
  for kind in ('capacity','gc2-installed','unknown','PASS'):
   self.current['contextKind']=kind
   with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 descendant'):self.call()
 def test_tail_v2_or_unknown_producer_cannot_enter_first_path(self):
  for name in ('prepare_key06_tail_funding_v2.py','unknown.py'):
   self.review['helper']={'path':str(self.m.E/name),'sha256':sha(TAIL)}
   with self.assertRaisesRegex(RuntimeError,'original tail-v1'):self.call()
 def test_tail_same_bytes_at_a_different_path_are_rejected(self):
  self.review['helper']={'path':str(self.root/TAIL.name),'sha256':sha(TAIL)}
  with self.assertRaisesRegex(RuntimeError,'original tail-v1'):self.call()
 def test_current_reader_cannot_be_relabelled_gc2_v2(self):
  self.review['runtimeHelper']={'path':str(self.m.E/'restart_same_claim_gc2_v2.py'),'sha256':'4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'}
  with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 runtime'):self.call()
 def test_tail_or_owner_file_digest_change_is_rejected(self):
  for name in (TAIL.name,LEGACY.name):
   path=self.m.E/name;old=path.read_bytes();path.write_bytes(old+b'\n# changed\n')
   with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.call()
   path.write_bytes(old)
 def test_runtime_reference_must_match_scope_and_review(self):
  self.scope['runtimeContext']=self.initial
  with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 runtime'):self.call()
 def test_only_actual_source_generation5_is_supported(self):
  for value in (4,6,True,'5'):
   self.scope['calendar']['epoch']=value
   with self.assertRaisesRegex(RuntimeError,'actual selected native successor'):self.call()
 def test_only_actual_successor_generation6_is_supported(self):
  for value in (5,7,True,'6'):
   self.funding['generation']=value
   with self.assertRaisesRegex(RuntimeError,'actual selected native successor'):self.call()
 def test_missing_or_wrong_selected_assignment_is_rejected(self):
  for value in (None,{'assignment':'33'*64}):
   self.scope['calendar']['selectedSuccessor']=value
   with self.assertRaisesRegex(RuntimeError,'actual selected native successor'):self.call()
 def test_original_physical_receipt_reference_is_mandatory(self):
  self.review['physical']=self.initial
  with self.assertRaisesRegex(RuntimeError,'exact completed original61'):self.call()
 def test_original_physical_plan_reference_is_mandatory(self):
  self.review['physicalPlan']=self.initial
  with self.assertRaisesRegex(RuntimeError,'exact completed original61'):self.call()
 def test_physical_shape_requires_gen6_completed_native_record(self):
  for field,value in (('schema','unknown'),('kind','series'),('number',7),('number',True),('genesis','44'*64),('allFourNativeSelectedAcceptance',1)):
   old=copy.deepcopy(self.physical);self.physical[field]=value;self.sync_physical()
   with self.assertRaisesRegex(RuntimeError,'original completed native funding'):self.call()
   self.physical=old;self.sync_physical()
 def test_physical_plan_requires_v6_initial_origin_and61(self):
  for field,value in (('schema','unknown'),('kind','series'),('number',7),('number',True),('physicalCoinCount',60),('physicalCoinCount',True),('runtimeHelper',self.tail),('initialRuntimeContext',self.runtime)):
   old=copy.deepcopy(self.plan);self.plan[field]=value;self.sync_plan()
   with self.assertRaisesRegex(RuntimeError,'actual pre-capacity v6 origin'):self.call()
   self.plan=old;self.sync_plan()
 def test_original_config_cannot_invent_capacity_or_other_genesis(self):
  for field,value in (('schema','unknown'),('runtimeContext',self.runtime),('genesis','55'*64),('capacity',self.initial)):
   original=copy.deepcopy(self.initial_config);self.initial_config[field]=value
   self.plan['initialContext']=self.write('original-cohort.json',self.initial_config);self.sync_plan()
   with self.assertRaisesRegex(RuntimeError,'source configuration differs'):self.call()
   self.initial_config=original;self.plan['initialContext']=self.write('original-cohort.json',original);self.sync_plan()
 def test_current_context_cannot_return_another_reference(self):
  self.current['contextRef']=self.initial
  with self.assertRaisesRegex(RuntimeError,'pre-capacity v6 descendant'):self.call()
 def test_current_owner_origin_cannot_be_substituted(self):
  self.current['initialOwnerRecovery']=self.runtime
  with self.assertRaisesRegex(RuntimeError,'original owner lineage changed'):self.call()
 def test_current_candidate_and_cli_are_exact(self):
  for field,value in (('candidate',self.initial),('candidateValue',{'status':'PASS'}),('cliBinary',self.initial)):
   old=self.current[field];self.current[field]=value
   with self.assertRaisesRegex(RuntimeError,'original owner lineage changed'):self.call()
   self.current[field]=old
 def test_current_genesis_is_retained(self):
  self.current['observed']['checkpoint']['genesis']='66'*64
  with self.assertRaisesRegex(RuntimeError,'original owner lineage changed'):self.call()

class SourceContractTests(unittest.TestCase):
 def test_final_dependency_set_contains_no_unresolved_or_later_producer(self):
  m=load(MAIN,'first_path_constants');self.assertNotIn('PENDING',MAIN.read_text())
  self.assertNotIn('TAIL_PRODUCERS',vars(m));self.assertIn('prepare_key06_tail_funding_v1.py',m.PINS)
  self.assertNotIn('prepare_key06_tail_funding_v2.py',m.PINS)
  for digest in m.PINS.values():self.assertRegex(digest,'^[0-9a-f]{64}$')
 def test_first_original_records_match_actual_readonly_mac_metadata(self):
  m=load(MAIN,'first_path_actual_record_pins')
  self.assertEqual(m.FIRST_PHYSICAL['sha256'],'40d61f38ea1a8743880e17ec74a0ad2919b2f42f631e2ce5d6a2bca0ef0802f1')
  self.assertEqual(m.FIRST_PHYSICAL_PLAN['sha256'],'5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9')
  self.assertEqual(m.FIRST_OWNER_RECOVERY['sha256'],'93a742b1f005a812400bb8fd3dde26815bd492823e550cc7fedff35807568985')
 def test_exact_approved_worker_scope_authority_and_runtime_bytes(self):
  m=load(MAIN,'first_path_source_pins')
  for name in ('prepare_native_worker_scope_future_v4.py','advance_same_claim_workers_future_v6.py'):
   self.assertEqual(m.PINS[name],sha(ROOT/'gc2_audit/future_producer_01'/name))
  self.assertEqual(m.PINS[LEGACY.name],sha(LEGACY));self.assertEqual(m.PINS[TAIL.name],sha(TAIL))
  self.assertEqual(m.PINS[AUTHORITY.name],sha(AUTHORITY))
  a=load(AUTHORITY,'first_path_exact_authority');self.assertEqual(m.NATIVE,a.NATIVE)
 def test_pending_names_exact_authority_and_explicit_first_path_proof(self):
  tree=ast.parse(MAIN.read_text());m=load(MAIN,'first_path_pending_record')
  record=next(n for n in ast.walk(tree) if isinstance(n,ast.Dict) and any(isinstance(k,ast.Constant) and k.value=='authorityVerifier' for k in n.keys))
  mapping={k.value:v for k,v in zip(record.keys,record.values) if isinstance(k,ast.Constant)}
  self.assertEqual(ast.dump(mapping['firstGen6PreCapacitySource']),ast.dump(ast.Name('first_path',ast.Load())))
  expression=ast.Expression(mapping['authorityVerifier']);ast.fix_missing_locations(expression)
  result=eval(compile(expression,'<actual-pending-authority>','eval'),vars(m))
  self.assertEqual(result,{'path':str(m.E/AUTHORITY.name),'sha256':sha(AUTHORITY)})
 def test_remaining_original_planner_authority_body_is_preserved(self):
  before={n.name:n for n in ast.parse(BASE.read_text()).body if isinstance(n,ast.FunctionDef)}
  after={n.name:n for n in ast.parse(MAIN.read_text()).body if isinstance(n,ast.FunctionDef)}
  self.assertEqual(set(after)-set(before),{'first_gen6_runtime'})
  class Restore(ast.NodeTransformer):
   def visit_Assign(self,node):
    if any(isinstance(t,ast.Name) and t.id=='first_path' for t in node.targets):return None
    return self.generic_visit(node)
   def visit_Expr(self,node):
    if isinstance(node.value,ast.Call) and any(isinstance(a,ast.Constant) and a.value=='native mempool requires is_orphan false; missing, alternate or orphan entries are refused' for a in node.value.args):return None
    return self.generic_visit(node)
   def visit_Dict(self,node):
    pairs=[(k,v) for k,v in zip(node.keys,node.values) if not isinstance(k,ast.Constant) or k.value not in ('authorityVerifier','firstGen6PreCapacitySource')]
    node.keys=[k for k,_ in pairs];node.values=[v for _,v in pairs];return self.generic_visit(node)
   def visit_Constant(self,node):
    if isinstance(node.value,str):
     node.value=node.value.replace('prepare_native_worker_scope_future_v4.py','prepare_native_worker_scope_future_v2.py').replace('advance_same_claim_workers_future_v6.py','advance_same_claim_workers_future_v2.py')
     if node.value=='is_orphan':node.value='isOrphan'
    return node
  for name in before:self.assertEqual(ast.dump(before[name],include_attributes=False),ast.dump(Restore().visit(copy.deepcopy(after[name])),include_attributes=False),name)

def main(out):
 if Path(out).exists():raise SystemExit('new report required')
 shape=load(SHAPE,'first_gen6_retained_shape_cases');shape.PLANNER=MAIN;shape.BASE=BASE;shape.WIRE=B/'native_worker_wire.py';shape.HERE=B
 excluded={'test_unfinalized_scope_pin_fails_closed','test_unfinalized_pacer_pin_fails_closed',
  'test_native_source_contract_pins_unchanged','test_all_other_source_and_authority_checks_unchanged'}
 names=[name for name in unittest.defaultTestLoader.getTestCaseNames(shape.NativeShapeTests) if name not in excluded]
 assert len(names)==19
 suite=unittest.TestSuite([shape.NativeShapeTests(name) for name in names])
 suite.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(FirstGen6Tests));suite.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(SourceContractTests))
 files=[MAIN,BASE,Path(__file__),SHAPE,LEGACY,TAIL,AUTHORITY,B/'native_worker_wire.py']
 files += [ROOT/'gc2_audit/future_producer_01'/name for name in ('prepare_native_worker_scope_future_v4.py','advance_same_claim_workers_future_v6.py')]
 files += [B/'fixtures'/name for name in shape.FIXTURE_PINS]
 pins={str(p):sha(p) for p in files};log=io.StringIO()
 with ExitStack() as guard:
  for name in ('run','Popen','call','check_call','check_output','getoutput','getstatusoutput'):guard.enter_context(patch.object(subprocess,name,denied('subprocess.'+name)))
  for name in ('socket','socketpair','create_connection'):guard.enter_context(patch.object(socket,name,denied('socket.'+name)))
  for name in ('system','popen','kill','killpg','fork','forkpty','posix_spawn','posix_spawnp'):
   if hasattr(os,name):guard.enter_context(patch.object(os,name,denied('os.'+name)))
  for name in dir(os):
   if name.startswith(('exec','spawn')) and callable(getattr(os,name)):guard.enter_context(patch.object(os,name,denied('os.'+name)))
  result=unittest.TextTestRunner(stream=log,verbosity=2).run(suite)
 unchanged=all(sha(p)==h for p,h in pins.items())
 report={'schema':'first-gen6-key06-planner-offline-review-v1','tests':result.testsRun,'passed':result.testsRun-len(result.failures)-len(result.errors),
  'failures':len(result.failures),'errors':len(result.errors),'skipped':len(result.skipped),'forbiddenCalls':DENIED,'inputFiles':pins,'inputsUnchanged':unchanged,
  'originalNativeMempoolCases':names,'newFirstGen6AndExactSourceBoundaries':result.testsRun-len(names),
  'nativeOperations':0,'rpcCalls':0,'signatures':0,'firstPlannerMainExecuted':False,'currentRuntimeAuthenticationClaimedByFixtures':False,
  'selectedKey06AcceptanceClaimed':False,'log':log.getvalue()}
 Path(out).write_text(json.dumps(report,indent=2)+'\n');print(log.getvalue(),end='')
 print(json.dumps({k:report[k] for k in ('tests','passed','failures','errors','skipped','forbiddenCalls','inputsUnchanged')}),flush=True)
 return 0 if result.wasSuccessful() and not DENIED and unchanged else 1
if __name__=='__main__':
 parser=argparse.ArgumentParser();parser.add_argument('--out',type=Path,required=True);args=parser.parse_args();raise SystemExit(main(args.out))
