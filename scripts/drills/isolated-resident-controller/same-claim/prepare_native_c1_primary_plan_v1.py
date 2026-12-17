#!/opt/homebrew/bin/python3
"""Read-only plan for one actual installed native ordinary C1 carrier.

Reads retained public authorities/journals and the same four held native peers.
It never signs, submits, mines, restarts, writes a permit or changes a fee route.
The separate typed C1 controller must review before root execution.
"""
from __future__ import annotations
import argparse,copy,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack,closing
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
CONTROLLER=E/'advance_same_claim_c1_primary_v1.py'
CONTROLLER_SHA='1fa9da2d615221edab9d533ac4a463441f9f43eb78f40aae757c213ba7c6e73e'
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(type(v) is dict and set(v)=={'path','sha256'},'exact public path/hash reference required')
 p=Path(v['path']);need(p.is_absolute() and p.is_file() and not p.is_symlink()
  and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed or noncanonical public reference');return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def same(a,b):return json.dumps(a,sort_keys=True,separators=(',',':'))==json.dumps(b,sort_keys=True,separators=(',',':'))
def main():
 p=argparse.ArgumentParser(description=__doc__)
 for name in ('runtime-context','worker-scope','observer-scope','job','original-stage','original-observer-receipt'):
  p.add_argument('--'+name,type=Path,required=True);p.add_argument('--'+name+'-sha256',required=True)
 p.add_argument('--maximum-c1-fee-sompi',type=int,required=True)
 p.add_argument('--maximum-children',type=int,default=16);p.add_argument('--max-wall-seconds',type=int,default=2400)
 p.add_argument('--out',type=Path,required=True);a=p.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin','authorized unoptimized Mac required')
 need(type(a.maximum_c1_fee_sompi) is int and 0<a.maximum_c1_fee_sompi<=700000
      and 3<=a.maximum_children<=16 and 30<=a.max_wall_seconds<=7200,'original C1 cap and finite proof bounds required')
 path=checked({'path':str(CONTROLLER),'sha256':CONTROLLER_SHA})
 spec=importlib.util.spec_from_file_location('c1_primary_controller',path);x=importlib.util.module_from_spec(spec);spec.loader.exec_module(x)
 g,b,w,k,o,q=x.boot();r=x.module(x.C1,x.C1_SHA,'c1_public_reader');paid=x.module(x.PAID,x.PAID_SHA,'c1_original_paid_binding')
 refs={name:{'path':str(getattr(a,name)),'sha256':getattr(a,name+'_sha256')}
       for name in ('runtime_context','worker_scope','observer_scope','job','original_stage','original_observer_receipt')}
 for value in refs.values():checked(value)
 scope=load(checked(refs['worker_scope']));owner=b.runtime_owner();c=owner.current_context(refs['runtime_context'])
 c.update(runtimeOwner=owner,held=c['observed'])
 need(scope['runtimeContext']==refs['runtime_context'] and scope['candidate']==c['candidate']
      and len(scope['gc2Groups'])==1,'one actual C1 installed runtime/scope required')
 installed=scope['gc2Groups'][0];funding=r.funding_binding(refs['job'],installed,w)
 value,actual=q.read(checked(refs['original_stage']));parsed=q.inspect(value,w)
 need(actual==refs['original_stage'] and parsed['kind']=='original','actual retained native Original group required')
 original_spec={'stage':refs['original_stage'],'observerReceipt':refs['original_observer_receipt'],
  'job':refs['job'],'kind':'original','claim':parsed['claim']}
 original=paid.group_binding(original_spec,refs['observer_scope'],w,q)
 need(scope['beforeDaa']<=funding['job']['expiry'],'C1 scope must retain the immutable original signed deadline')
 head=scope['source'];r.checkpoint10(head,w)
 need(head['blue']+a.maximum_children<scope['beforeBlue'],'C1 proof budget reaches exclusive blue boundary')
 base={'schema':'same-claim-native-worker-future-advance-plan-v1','purpose':'Exact native ordinary C1 preflight',
  'runtimeContext':refs['runtime_context'],'parent':{n:head[n] for n in ('block','blue','daa')},
  'mode':'empty','children':1,'minimumChildren':1,'beforeBlue':scope['beforeBlue'],'beforeDaa':scope['beforeDaa'],
  'stopAtDaa':None,'stopAtSuccessor':True,'maxWallSeconds':a.max_wall_seconds,'transactions':[],
  'addresses':[installed['payerAddress']],'boundsEvidence':[refs['worker_scope']],
  'queriesBefore':[],'queriesEach':[],'queriesAfter':[],'workerScope':refs['worker_scope']}
 base=g.scope_context(c,base,b,w,k)
 o.validate_scope(c,refs['observer_scope']);c['driver']=o.scoped_driver(c,refs['observer_scope'])
 native_sources={'paid':q.validate_source(c['candidateValue']),'wire':w.validate_source(c['candidateValue']),
  'c1':r.validate_source(c['candidateValue'])}
 need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==E and not a.out.exists(),'new direct E output required')
 with ExitStack() as locks:
  for lock in (b.REPO/'target/.palw-native-validation.lock',b.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(lock.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].scan_operators(c['recovery']);before=owner.capture(c,require_synced=True)
  need(same(before['checkpoint'],head),'fresh runtime10 capture must match exact source scope10')
  native=g.pool_state(c,w);need(native['sink']==head['block'],'C1 native mempool moved from actual held parent')
  point=r.token(funding['coin']['outpoint'])
  matches=[v for v in native['pool'].values() if any(r.token(i['previousOutpoint'])==point for i in v['transaction']['inputs'])]
  need(len(matches)==1,'one already-submitted native C1 carrier must spend its original ordinary coin')
  tx=matches[0]['transaction'];fee=matches[0]['fee'];need(0<fee<=a.maximum_c1_fee_sompi,'actual C1 fee exceeds explicit review budget')
  journal=w.verify_journal(tx,head,funding['entry'],funding['coin'],installed['payerScriptPublicKey'],funding['journal'])
  need(journal['feeSompi']==fee,'actual native C1 fee differs from retained journal')
  frame=r.frame_projection(w.hexbytes(tx['payload']),installed['contract']['protocolProfile'],parsed['claim'],w)
  frame_ref=ref(Path(funding['journal'])/frame['retainedFilename'])
  checked(frame_ref);need(Path(frame_ref['path']).read_bytes()==w.hexbytes(tx['payload']),'C1 native quorum frame differs from payload')
  points=sorted((point,tx['id']+':0'));rows=[]
  for n in range(1,5):
   with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
    request=lambda name,args=None:c['audit'].request(peer,name) if args is None else c['audit'].request(peer,name,args)
    dag=request('getBlockDagInfo');info=request('getInfo');status=request('getPalwNodeStatus')
    mempool=request('getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})
    coins=request('getUtxosByAddresses',{'addresses':[installed['payerAddress']]})['entries']
    backing=request('getPalwAcceptanceReads',{'reserveBlocks':[],'outpoints':points})
    rows.append({'node':n,'before':dag,'info':info,'status':status,'mempool':mempool,
     'publicUtxos':coins,'backing':backing,'after':request('getBlockDagInfo')})
  a.out.mkdir(mode=0o700);c['evidenceOut']=a.out
  initial_original=dict(original,original={'stage':refs['original_stage'],'projection':parsed})
  selected=paid.selected_original_binding(c,g,w,{'checkpoint':head},initial_original)
  after=owner.capture(c,require_synced=True)
  need(all(same(before[name],after[name]) for name in ('checkpoint','clockSha256','processes','nodes'))
       and same(g.pool_state(c,w),native),'C1 source/pending/process/clock changed during read-only preflight')
  owner.preserve(before['protected'],after['protected'])
  review={'schema':'same-claim-native-c1-fee-preflight-v1','helper':ref(Path(__file__).resolve()),
   'controller':{'path':str(CONTROLLER),'sha256':CONTROLLER_SHA},'candidate':c['candidate'],
   'runtimeContext':refs['runtime_context'],'workerScope':refs['worker_scope'],'source':head,
   'transaction':tx,'feeSompi':fee,'maximumFeeSompi':a.maximum_c1_fee_sompi,
   'fourPeers':rows,'before':save(a.out/'before.json',before),'after':save(a.out/'after.json',after),
   'nativeSources':native_sources,'ordinaryC1NotAReservationRoute':True,
   'otherPendingNeedUnchangedNativeWorkerReview':sorted(set(native['pool'])-{tx['id']}),
   'runtimeOperations':0,'helperSignatures':0,'helperSubmissions':0,'nativeSelectedAcceptanceVerified':False}
  review_ref=save(a.out/'native-fee-review.json',review)
  authority={'schema':r.AUTHORITY_SCHEMA,'helper':ref(Path(__file__).resolve()),'candidate':c['candidate'],
   'runtimeContext':refs['runtime_context'],'workerScope':refs['worker_scope'],'source':head,'installedGroup':installed,
   'job':refs['job'],'originalStage':refs['original_stage'],'originalObserverReceipt':refs['original_observer_receipt'],
   'fundingReceipt':funding['receipt'],'fundingGrant':funding['grant'],
   'signedJournal':{name:journal['journal'][0][name] for name in ('path','sha256')},'frame':frame_ref,
   'coin':funding['coin'],'feeSompi':fee,'maximumFeeSompi':a.maximum_c1_fee_sompi,
   'nativeFeeReview':review_ref,'selectedOriginalAtPreparation':selected}
  group={'stage':None,'observerReceipt':refs['original_observer_receipt'],'job':refs['job'],'kind':'ordinary-c1','claim':parsed['claim']}
  r.bind_authority(authority,group,refs['observer_scope'],w,q,paid)
  group['stage']=save(a.out/'c1-authority.json',authority)
  intent={'txid':tx['id'],'kind':'native-ordinary-c1','feeSompi':fee,
   'publicEvidence':[group['stage'],group['observerReceipt'],group['job'],refs['original_stage'],frame_ref,review_ref]}
  plan=dict(base,schema='same-claim-native-c1-primary-advance-plan-v1',purpose='One actual native ordinary C1 carrier and selected proof tail',
   mode='transactions',children=a.maximum_children,minimumChildren=3,transactions=[intent],
   boundsEvidence=[refs['worker_scope'],group['stage'],review_ref],observerScope=refs['observer_scope'],group=group,previousOperation=None)
  x.validate_plan(plan,g,b);result=save(a.out/'plan.json',plan)
  save(a.out/'preparation.json',{'schema':'same-claim-native-c1-plan-preparation-v1','helper':ref(Path(__file__).resolve()),
   'controller':{'path':str(CONTROLLER),'sha256':CONTROLLER_SHA},'plan':result,'authority':group['stage'],
   'source':head,'feeSompi':fee,'runtimeOperations':0,'helperSignatures':0,'helperSubmissions':0,
   'nativeSelectedAcceptanceVerified':False,'next':'root must run the exact C1 controller review and execute against this same held source'})
  print(json.dumps({'plan':result,'authority':group['stage'],'nativeFeeReview':review_ref,'source':head,'runtimeOperations':0}),flush=True)
if __name__=='__main__':main()
