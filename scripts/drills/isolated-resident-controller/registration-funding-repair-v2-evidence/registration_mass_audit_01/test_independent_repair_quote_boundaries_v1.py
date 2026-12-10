#!/usr/bin/env python3
"""Independent exact native-quote and pre-signature reserve boundaries.

Runs the production repair_quote/repair_reserve functions as parsed from the
explicitly pinned source. Native source/output transport is never invoked.
The top-up quotes are exact retained native records; the two-input quote is an
explicit synthetic worst-fee boundary, not a native quotation or acceptance.
"""
from __future__ import annotations
import argparse, ast, contextlib, copy, ctypes, hashlib, json, os, re, socket, subprocess
from pathlib import Path
from unittest.mock import patch

B=Path(__file__).resolve().parent
FIX=B.parent/'registration_mass_repair_01'
GUARDS=B.parent/'retirement_wallet_v2/native-source/retained_public_identifier_guards.py'

def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def need(ok,why):
 if not ok:raise RuntimeError(why)

def main():
 p=argparse.ArgumentParser();p.add_argument('--source',type=Path,required=True)
 p.add_argument('--source-sha256',required=True);p.add_argument('--out',type=Path,required=True);a=p.parse_args()
 need(sha(a.source)==a.source_sha256,'production source pin differs')
 manifest=json.loads((FIX/'SAVED_PUBLIC_SOURCES.json').read_text())
 pins={str(a.source.resolve()):sha(a.source),str(GUARDS):sha(GUARDS),str(Path(__file__).resolve()):sha(__file__)}
 for item in manifest:
  path=FIX/item['saved'];need(sha(path)==item['sha256'],'saved public source changed');pins[str(path)]=sha(path)
 actual=json.loads((FIX/'actual/14-review.json').read_text())
 accepted=json.loads((FIX/'actual/00-accepted.json').read_text())
 head=actual['source'];tail=accepted['observations'][0]['outputs'][1];original=accepted['observations'][0]['outputs'][0]
 inputs=[{'outpoint':tail['outpoint'],'utxoEntry':tail['utxoEntry']}]
 quote_names=['actual/12-node-1.topup-quote.json','actual/06-node-2.topup-quote.json',
              'actual/08-node-3.topup-quote.json','actual/11-node-4.topup-quote.json']
 quotes=[json.loads((FIX/name).read_text()) for name in quote_names]
 need(all(q==quotes[0] for q in quotes),'actual four quotes differ')
 need(sha(FIX/'actual/14-review.json')=='a710bf3bf7db4dea64157e0a77bfa9f9078913a49cdd6df8e5f7b0f5a5380699','actual prequote pin differs')
 need(sha(FIX/'actual/00-accepted.json')=='ccfd872e9208867b2ce8bdc0b942694ff5dbf7f4c14e40b4a0eef4444e9fd439','original accepted funding changed')
 q=quotes[0];ns={'need':need,'re':re}
 exec(compile(ast.parse(GUARDS.read_text()),str(GUARDS),'exec'),ns)
 tree=ast.parse(a.source.read_text())
 constants={'FEE_MAX','REPAIR_TOPUP','REGISTRATION_FLOAT','REPAIR_REGISTRATION_FLOAT','STANDARD_TX_MASS'}
 pure=[]
 for node in tree.body:
  if isinstance(node,ast.Assign) and any(isinstance(t,ast.Name) and t.id in constants for t in node.targets):pure.append(node)
  if isinstance(node,ast.FunctionDef) and node.name in ('repair_quote','repair_reserve'):pure.append(node)
 need({n.name for n in pure if isinstance(n,ast.FunctionDef)}=={'repair_quote','repair_reserve'},'pure production boundary missing')
 exec(compile(ast.Module(body=pure,type_ignores=[]),str(a.source),'exec'),ns)
 results=[];denied=[]
 def reject(*args,**kwargs):denied.append('forbidden external API');raise AssertionError('forbidden external API')
 def case(name,fn,error=None):
  caught=None
  try:fn();ok=error is None
  except BaseException as e:caught=repr(e);ok=error is not None and isinstance(e,RuntimeError)
  results.append({'name':name,'pass':ok,'error':caught,'expectedRejection':error is not None})
 def check_quote(value,expected=inputs):
  return ns['repair_quote'](value,head,q['from'],q['to'],tail['utxoEntry']['scriptPublicKey'],100000000,expected)
 def mutated(fn):
  v=copy.deepcopy(q);fn(v);return lambda:check_quote(v)
 with contextlib.ExitStack() as guard:
  for name in ('run','Popen','call','check_call','check_output'):guard.enter_context(patch.object(subprocess,name,reject))
  for name in ('socket','socketpair','create_connection'):guard.enter_context(patch.object(socket,name,reject))
  for name in ('system','popen','kill','fork','forkpty','posix_spawn','posix_spawnp','execv','execve','execvp','execvpe'):
   if hasattr(os,name):guard.enter_context(patch.object(os,name,reject))
  guard.enter_context(patch.object(ctypes,'CDLL',reject))
  for index,value in enumerate(quotes,1):case(f'actual node{index} native unsigned topup quote',lambda value=value:check_quote(value))
  for name,key,value in (
   ('wrong parent','checkpoint','ef'*64),('wrong genesis','genesis','ef'*64),
   ('wrong params','consensusParamsId','ef'*32),('wrong schedule','consensusScheduleId','ef'*32),
   ('wrong payer','from',q['to']),('wrong payee','to',q['from']),
   ('changed transfer amount','amountSompi',100000001),('boolean amount','amountSompi',True),
   ('changed fee ceiling','maximumFeeSompi',5000001),('boolean fee ceiling','maximumFeeSompi',True),
   ('coinbase only','coinbaseOnly',True),('stale virtual DAA','virtualDaaScore',head['daa']-1),
   ('boolean virtual DAA','virtualDaaScore',True),('fee above old cap','feeSompi',5000001),
   ('zero fee','feeSompi',0),('boolean fee','feeSompi',True),('changed block cap','maxBlockMass',480000),
   ('change conservation','changeSompi',q['changeSompi']+1)):
   case(name,mutated(lambda v,k=key,x=value:v.update({k:x})),RuntimeError)
  for field in ('computeMass','transientMass','storageMass'):
   case(field+' rejects481k despite native block500k',mutated(lambda v,k=field:v.update({k:480001})),RuntimeError)
   case(field+' rejects bool',mutated(lambda v,k=field:v.update({k:True})),RuntimeError)
   v=copy.deepcopy(q);v[field]=480000
   case(field+' exact480k boundary',lambda v=v:check_quote(v))
  for name,fn in (
   ('extra input',lambda v:v['inputs'].append(copy.deepcopy(v['inputs'][0]))),
   ('wrong input point',lambda v:v['inputs'][0]['outpoint'].update(transactionId='ef'*64)),
   ('wrong input script',lambda v:v['inputs'][0]['utxoEntry'].update(scriptPublicKey='0000')),
   ('coinbase input',lambda v:v['inputs'][0]['utxoEntry'].update(isCoinbase=True)),
   ('boolean input amount',lambda v:v['inputs'][0]['utxoEntry'].update(amount=True)),
   ('boolean input DAA',lambda v:v['inputs'][0]['utxoEntry'].update(blockDaaScore=True)),
   ('boolean input index',lambda v:v['inputs'][0]['outpoint'].update(index=True))):
   case(name,mutated(fn),RuntimeError)
  for remaining,latest in ((12,5700),(11,5703),(10,5706)):
   good=dict(head,blue=latest,daa=2956)
   case(f'remaining{remaining} last admissible source',lambda h=good,n=remaining:ns['repair_reserve'](h,n))
   case(f'remaining{remaining} exact exclusive blue',lambda h=dict(good,blue=latest+1),n=remaining:ns['repair_reserve'](h,n),RuntimeError)
   case(f'remaining{remaining} exact release DAA',lambda h=dict(good,daa=2957),n=remaining:ns['repair_reserve'](h,n),RuntimeError)
  for name,h,n in [('boolean blue',dict(head,blue=True),12),('float DAA',dict(head,daa=2848.0),12),
                   ('unknown remaining count',head,9),('boolean remaining count',head,True)]:
   case(name,lambda h=h,n=n:ns['repair_reserve'](h,n),RuntimeError)
  # Hypothetical worst-fee quote, clearly separate from genuine native records.
  synthetic=copy.deepcopy(q);spk=original['utxoEntry']['scriptPublicKey']
  top={'outpoint':{'transactionId':'ee'*64,'index':0},'utxoEntry':dict(original['utxoEntry'],amount=100000000)}
  exact2=[{'outpoint':original['outpoint'],'utxoEntry':original['utxoEntry']},top]
  collateral=actual['unchangedCollateralSompi'];synthetic.update(inputs=copy.deepcopy(exact2),
   amountSompi=collateral+50000000,feeSompi=5000000,changeSompi=50000000,
   computeMass=50000,transientMass=80000,storageMass=80000)
  synthetic['from']=synthetic['to']=original['address']
  check_two=lambda v:ns['repair_quote'](v,head,original['address'],original['address'],spk,collateral+50000000,exact2)
  case('synthetic exact2 and worst old fee5m leaves50m change',lambda:check_two(synthetic))
  bad=copy.deepcopy(synthetic);bad['inputs'].reverse()
  case('synthetic wrong native input order',lambda:check_two(bad),RuntimeError)
  fewer=copy.deepcopy(synthetic);fewer['inputs']=fewer['inputs'][:1]
  case('synthetic single old funding cannot cover repaired amount',lambda:check_two(fewer),RuntimeError)
  need(4*10**12//4750000==842105 and 4*10**12//50000000==80000 and 4*10**12//45000000==88888,
       'fixed native storage arithmetic differs')
 unchanged=all(sha(path)==digest for path,digest in pins.items())
 report={'schema':'independent-registration-repair-quote-reserve-boundaries-v1','source':{'path':str(a.source.resolve()),'sha256':a.source_sha256},
  'inputFiles':pins,'tests':len(results),'passed':sum(r['pass'] for r in results),'failed':sum(not r['pass'] for r in results),
  'results':results,'forbiddenCalls':denied,'inputsUnchanged':unchanged,'nativeOperations':0,'signatures':0,'submissions':0,
  'scope':'Real production pure quote/reserve functions, exact four saved native topup quotes; explicitly synthetic two-input worst-fee quote. No full graph/native acceptance claim.'}
 with a.out.open('x') as f:json.dump(report,f,indent=2,sort_keys=True);f.write('\n')
 print(json.dumps({k:report[k] for k in ('tests','passed','failed','forbiddenCalls','inputsUnchanged')},sort_keys=True))
 raise SystemExit(0 if report['failed']==0 and not denied and unchanged else 1)

if __name__=='__main__':main()
