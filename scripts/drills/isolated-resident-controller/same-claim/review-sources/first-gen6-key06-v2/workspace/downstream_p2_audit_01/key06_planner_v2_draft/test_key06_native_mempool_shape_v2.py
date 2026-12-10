#!/usr/bin/env python3
"""Offline native mempool shape regression for the staged KEY06 planner.

Executes the exact source loop and its two postconditions, with the real pinned
wire codec and four retained native RPC responses. Those responses are ordinary
float transactions, not KEY06 admission evidence. The remaining planner/native
authority body is checked unchanged; main, RPC, signing and pacing never run.
"""
from __future__ import annotations
import argparse
import ast
import copy
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import unittest
from contextlib import ExitStack
from unittest.mock import patch

HERE=Path(__file__).resolve().parent
PLANNER=HERE/'prepare_native_key06_plan_v2.py'
BASE=HERE/'prepare_native_key06_plan_base_v1.py'
WIRE=HERE/'native_worker_wire.py'
FIXTURE_PINS={
 'readback.json':'07275da928345d49d0cc8d81ed9b51cdc9b8ead78f70ec341cc890c0b91e1ef1',
 'node-1.json':'341b243d87035ced21d4a9665aecf27606c6e7d9f1ed1e3abfeb34ef1260c290',
 'node-2.json':'7be4cfc7b77750e96b9cc49992dd5e612d1ec3794c6ab9fdad0b685876a13648',
 'node-3.json':'b65c9ae43d6c59c7791b3214f4726174cd22409aee52a6a38f24afa2bed4f05e',
 'node-4.json':'0c5a217a3816d94d773eeb9785fcdf6393bd8116d51dd6cf73387d88750be5c1'}
DENIED=[]
def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def load(path,name):
 spec=importlib.util.spec_from_file_location(name,path)
 module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
def deny(name):
 def stop(*args,**kwargs):DENIED.append(name);raise AssertionError('external operation forbidden: '+name)
 return stop
def exact_loop(source):
 main=next(x for x in ast.parse(source).body if isinstance(x,ast.FunctionDef) and x.name=='main')
 matches=[]
 for parent in ast.walk(main):
  body=getattr(parent,'body',None)
  if not isinstance(body,list):continue
  for index,node in enumerate(body):
   if isinstance(node,ast.For) and isinstance(node.target,ast.Name) and node.target.id=='entry' and isinstance(node.iter,ast.Name) and node.iter.id=='pool':
    matches.append(body[index:index+3])
 assert len(matches)==1 and len(matches[0])==3
 for marker,node in zip(('not all four exact native KEY06','pending transaction collides'),matches[0][1:]):
  assert marker in ast.unparse(node)
 return compile(ast.fix_missing_locations(ast.Module(body=matches[0],type_ignores=[])),str(PLANNER),'exec')

class NativeShapeTests(unittest.TestCase):
 @classmethod
 def setUpClass(cls):
  assert sha(BASE)=='efff609acc6b25d758d83112063c049afc754e2304849f78327fcb049b936759'
  assert sha(WIRE)=='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
  for name,wanted in FIXTURE_PINS.items():assert sha(HERE/'fixtures'/name)==wanted
  cls.planner=load(PLANNER,'key06_shape_planner');cls.wire=load(WIRE,'key06_shape_wire')
  cls.loop=exact_loop(PLANNER.read_text());cls.old_loop=exact_loop(BASE.read_text())
  cls.records=[json.loads((HERE/'fixtures'/f'node-{i}.json').read_text()) for i in range(1,5)]
 def setUp(self):
  self.entry=copy.deepcopy(self.records[0]['pool']['mempoolEntries'][0])
  self.expected=self.wire.core(self.entry['transaction'])
 def run_loop(self,entries,old=False,expected=None,fee=None):
  tx=self.expected if expected is None else expected
  ns={'pool':copy.deepcopy(entries),'expected':{tx['id']:copy.deepcopy(tx)},
      'public':[{'txid':tx['id'],'feeSompi':self.entry['fee'] if fee is None else fee}],
      'wire':self.wire,'need':self.planner.need,'point':self.planner.point,
      'targets':{},'additional':[],'spent':{}}
  exec(self.old_loop if old else self.loop,ns)
  return ns
 def changed_entry(self,**updates):
  value=copy.deepcopy(self.entry);value.update(updates);return value
 def other_entry(self,collide=False):
  value=copy.deepcopy(self.entry);tx=value['transaction'];tx['lockTime']+=1
  if not collide:tx['inputs'][0]['previousOutpoint']['index']+=1
  tx['verboseData']['transactionId']=self.wire.transaction_id(tx)
  return value
 def test_all_four_actual_native_rpc_rows_use_exact_snake_case(self):
  for seat,record in enumerate(self.records,1):
   with self.subTest(node=seat):
    self.assertEqual(record['node'],seat)
    self.assertEqual(record['before']['sink'],record['after']['sink'])
    entries=record['pool']['mempoolEntries'];self.assertEqual(len(entries),1)
    self.assertIs(entries[0]['is_orphan'],False);self.assertNotIn('isOrphan',entries[0])
    out=self.run_loop(entries);self.assertEqual(list(out['targets']),[self.expected['id']])
    self.assertEqual(out['additional'],[])
 def test_original_camel_case_loop_reproduces_saved_shape_failure(self):
  with self.assertRaises(KeyError):self.run_loop([self.entry],old=True)
 def test_missing_orphan_field_rejected(self):
  value=self.changed_entry();del value['is_orphan']
  with self.assertRaises(RuntimeError):self.run_loop([value])
 def test_camel_case_only_is_not_a_fallback(self):
  value=self.changed_entry();value['isOrphan']=value.pop('is_orphan')
  with self.assertRaises(RuntimeError):self.run_loop([value])
 def test_native_true_rejected_even_with_false_camel_case(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan=True,isOrphan=False)])
 def test_integer_zero_is_not_false(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan=0)])
 def test_integer_one_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan=1)])
 def test_none_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan=None)])
 def test_string_false_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan='false')])
 def test_empty_list_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.changed_entry(is_orphan=[])])
 def test_non_object_entry_has_typed_refusal(self):
  with self.assertRaises(RuntimeError):self.run_loop([False])
 def test_unrelated_orphan_is_not_carried_as_native_pending(self):
  other=self.other_entry();other['is_orphan']=True
  with self.assertRaises(RuntimeError):self.run_loop([self.entry,other])
 def test_other_native_pending_preserves_old_evidence_field_label(self):
  other=self.other_entry();out=self.run_loop([self.entry,other])
  self.assertEqual(len(out['additional']),1)
  self.assertEqual(set(out['additional'][0]),{'id','transaction','fee','isOrphan'})
  self.assertIs(out['additional'][0]['isOrphan'],False)
 def test_duplicate_exact_target_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.entry,self.entry])
 def test_wrong_quoted_target_fee_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.entry],fee=self.entry['fee']+1)
 def test_changed_signature_bytes_rejected_against_retained_target(self):
  value=self.changed_entry();value['transaction']['inputs'][0]['signatureScript']+='00'
  with self.assertRaises(RuntimeError):self.run_loop([value])
 def test_missing_exact_target_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([])
 def test_pending_fee_input_collision_rejected(self):
  with self.assertRaises(RuntimeError):self.run_loop([self.entry,self.other_entry(collide=True)])
 def test_stale_cached_native_transaction_id_rejected(self):
  value=self.changed_entry();value['transaction']['lockTime']+=1
  with self.assertRaises(RuntimeError):self.run_loop([value])
 def test_unfinalized_scope_pin_fails_closed(self):
  value=self.planner.PINS['prepare_native_worker_scope_future_v3.py']
  self.assertEqual(value,'PENDING_FINAL_REVIEWED_SCOPE_SHA256')
  with self.assertRaises(RuntimeError):self.planner.checked({'path':str(PLANNER),'sha256':value})
 def test_unfinalized_pacer_pin_fails_closed(self):
  value=self.planner.PINS['advance_same_claim_workers_future_v5.py']
  self.assertEqual(value,'PENDING_FINAL_REVIEWED_PACER_SHA256')
  with self.assertRaises(RuntimeError):self.planner.checked({'path':str(PLANNER),'sha256':value})
 def test_native_source_contract_pins_unchanged(self):
  original=load(BASE,'key06_original_contract')
  self.assertEqual(self.planner.NATIVE,original.NATIVE)
  self.assertEqual((self.planner.BODY,self.planner.PROPOSAL,self.planner.PAYLOAD),(3045,472,34436))
 def test_all_other_source_and_authority_checks_unchanged(self):
  original=BASE.read_text()
  for old,new in (
    ('prepare_native_worker_scope_future_v2.py','prepare_native_worker_scope_future_v3.py'),
    ('advance_same_claim_workers_future_v2.py','advance_same_claim_workers_future_v5.py'),
    ('138bff702b45c78bf8b8f684181b98da8bfccc6bcca858acfaff60528d341236','PENDING_FINAL_REVIEWED_SCOPE_SHA256'),
    ('08c34b74caf8fa35d91c2d05c94dc83b9fd619c194eb2fee849aff0bc146f178','PENDING_FINAL_REVIEWED_PACER_SHA256'),
    ("entry['isOrphan']","entry['is_orphan']"),
    ("    for entry in pool:\n     tx=wire.core(entry['transaction']);wire.encode(tx)",
     "    for entry in pool:\n     need(isinstance(entry,dict) and entry.get('is_orphan') is False,\n          'native mempool requires is_orphan false; missing, alternate or orphan entries are refused')\n     tx=wire.core(entry['transaction']);wire.encode(tx)")):
   self.assertIn(old,original);original=original.replace(old,new)
  self.assertEqual(PLANNER.read_text(),original)

def main():
 parser=argparse.ArgumentParser();parser.add_argument('--out',type=Path,required=True);args=parser.parse_args()
 if args.out.exists():raise SystemExit('new output required')
 files=[PLANNER,BASE,WIRE,Path(__file__)]+[HERE/'fixtures'/name for name in FIXTURE_PINS]
 before={str(p):sha(p) for p in files};log=io.StringIO()
 with ExitStack() as guard:
  for name in ('run','Popen','call','check_call','check_output','getoutput','getstatusoutput'):guard.enter_context(patch.object(subprocess,name,side_effect=deny('subprocess.'+name)))
  for name in ('socket','create_connection'):guard.enter_context(patch.object(socket,name,side_effect=deny('socket.'+name)))
  for name in ('system','popen','kill','killpg','fork','forkpty','posix_spawn','posix_spawnp'):
   if hasattr(os,name):guard.enter_context(patch.object(os,name,side_effect=deny('os.'+name)))
  for name in dir(os):
   if name.startswith(('exec','spawn')) and callable(getattr(os,name)):guard.enter_context(patch.object(os,name,side_effect=deny('os.'+name)))
  result=unittest.TextTestRunner(stream=log,verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(NativeShapeTests))
 after={str(p):sha(p) for p in files};assert before==after
 out={'schema':'key06-native-mempool-shape-offline-review-v2','status':'PASS' if result.wasSuccessful() and not DENIED else 'FAIL',
  'testsRun':result.testsRun,'failures':len(result.failures),'errors':len(result.errors),'skipped':len(result.skipped),
  'files':before,'sourcesUnchanged':True,'externalActionsAttempted':DENIED,'nativeCommands':0,'rpcCalls':0,'signatures':0,'clockWrites':0,
  'finalFuturePinsResolved':False,'fullPlannerMainRun':False,'key06NativeAdmissionVerified':False,
  'testedBoundary':'Exact main-loop AST and its original completeness/collision assertions; real pinned wire codec and four retained ordinary native RPC response shapes.',
  'log':log.getvalue()}
 with args.out.open('x') as f:json.dump(out,f,indent=2,sort_keys=True);f.write('\n')
 print(log.getvalue(),end='');print(json.dumps({k:out[k] for k in ('status','testsRun','failures','errors','skipped','externalActionsAttempted')}))
 return 0 if out['status']=='PASS' else 1
if __name__=='__main__':raise SystemExit(main())
