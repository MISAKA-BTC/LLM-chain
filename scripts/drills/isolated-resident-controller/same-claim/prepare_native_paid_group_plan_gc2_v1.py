#!/opt/homebrew/bin/python3
"""Read-only materializer for one exact already-submitted native paid group.
It quotes the actual four-peer envelope fees and public coins, creates a
reviewable bounded plan, and never signs, submits, mines, restarts or changes a key.
"""
from __future__ import annotations
import argparse,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack,closing
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
CONTROLLER=E/'advance_same_claim_paid_groups_gc2_v1.py';CONTROLLER_SHA='8c024169123bbeed482dea397934e84ccb4fbbe18bf58a6498fc9abe1e23ee66'
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def checked(v):
 p=Path(v['path']);need(set(v)=={'path','sha256'} and p.is_absolute() and p.is_file() and not p.is_symlink()
  and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical public reference');return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return {'path':str(p),'sha256':sha(p)}
def reference(a,name):
 path=getattr(a,name);digest=getattr(a,name+'_sha256')
 need((path is None)==(digest is None),'a public path and exact SHA are required together')
 return None if path is None else {'path':str(path),'sha256':digest}
def main():
 p=argparse.ArgumentParser(description=__doc__)
 for name in ('runtime-context','worker-scope','observer-scope','stage','observer-receipt','job','previous-operation'):
  p.add_argument('--'+name,type=Path);p.add_argument('--'+name+'-sha256')
 p.add_argument('--kind',choices=('exec','original','g14','final','award'))
 p.add_argument('--address',action='append',default=[]);p.add_argument('--maximum-group-fee-sompi',type=int,required=True)
 p.add_argument('--minimum-children',type=int);p.add_argument('--maximum-children',type=int,default=16)
 p.add_argument('--max-wall-seconds',type=int,default=2400);p.add_argument('--out',type=Path,required=True)
 a=p.parse_args();os.umask(0o077);need(__debug__ and sys.platform=='darwin','authorized unoptimized Mac required')
 path=checked({'path':str(CONTROLLER),'sha256':CONTROLLER_SHA});s=importlib.util.spec_from_file_location('paid_group_controller',path)
 x=importlib.util.module_from_spec(s);s.loader.exec_module(x);g,b,w,k,o,q=x.boot()
 refs={name:reference(a,name) for name in ('runtime_context','worker_scope','observer_scope','stage','observer_receipt','job','previous_operation')}
 need(all(refs[name] for name in ('runtime_context','worker_scope','observer_scope')),'actual runtime/worker/observer scopes are required')
 new=refs['stage'] is not None
 need(all(refs[name] is not None for name in ('observer_receipt','job')) and a.kind is not None if new
      else refs['observer_receipt'] is None and refs['job'] is None and a.kind is None,'one complete actual native stage authority required')
 need(new or refs['previous_operation'] is not None,'retained native stage or partial operation required')
 need(0<=a.maximum_group_fee_sompi<(1<<64) and (a.maximum_group_fee_sompi>0 if new else a.maximum_group_fee_sompi==0),
      'explicit native fee budget must be positive for a new group and zero for continuation')
 addresses=sorted(set(a.address));need(addresses and len(addresses)<=64 and all(v.startswith('misakadev:') for v in addresses),'exact bounded public payer/change addresses required')
 scope=load(checked(refs['worker_scope']));owner=b.runtime_owner();c=owner.current_context(refs['runtime_context']);c.update(runtimeOwner=owner,held=c['observed'])
 need(scope['runtimeContext']==refs['runtime_context'] and scope['candidate']==c['candidate'],'worker scope runtime/candidate differs')
 observers,_=o.validate_scope(c,refs['observer_scope']);c['driver']=o.scoped_driver(c,refs['observer_scope'])
 group=None;parsed=None
 if new:
  value,actual=q.read(checked(refs['stage']));need(actual==refs['stage'],'actual saved packet changed');parsed=q.inspect(value,w)
  need(parsed['kind']==a.kind,'native paid stage differs from requested family')
  group={'stage':refs['stage'],'observerReceipt':refs['observer_receipt'],'job':refs['job'],'kind':a.kind,'claim':parsed['claim']}
  x.group_binding(group,refs['observer_scope'],w,q)
 q.validate_source(c['candidateValue']);w.validate_source(c['candidateValue'])
 with ExitStack() as locks:
  for path in (b.REPO/'target/.palw-native-validation.lock',b.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].scan_operators(c['recovery']);before=owner.capture(c,require_synced=True);native=g.pool_state(c,w)
  need(native['sink']==before['checkpoint']['block'] and scope['source']==before['checkpoint'],'fresh selected worker scope and held parent required')
  rows=[];ids=[] if parsed is None else parsed['transactionIds'];total=0
  if parsed is not None:
   need(set(ids)<=set(native['pool']),'whole already-submitted native group must be present at all four peers')
   for tx in parsed['transactions']:
    entry=native['pool'][tx['id']];need(entry['transaction']==tx,'native mempool differs from exact saved signed bytes')
    need(0<entry['fee']<=a.maximum_group_fee_sompi,'native group fee exceeds explicit reviewed group budget');total+=entry['fee']
  need(total<=a.maximum_group_fee_sompi,'actual native group exceeds explicit total review budget')
  points=[]
  if parsed is not None:
   for tx in parsed['transactions']:
    points.extend(g.token(i['previousOutpoint']) for i in tx['inputs'])
  public=[]
  for n in range(1,5):
   with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
    dag=c['audit'].request(peer,'getBlockDagInfo');need(dag['sink']==before['checkpoint']['block'],'paid fee quote parent moved')
    entries=c['audit'].request(peer,'getUtxosByAddresses',{'addresses':addresses})['entries']
    selected=sorted([v for v in entries if g.token(v['outpoint']) in points],key=lambda v:g.token(v['outpoint']))
    need(len(selected)==len(points),'public addresses do not cover every native paid funding input')
    reads=c['audit'].request(peer,'getPalwAcceptanceReads',{'reserveBlocks':[],'outpoints':sorted(points)}) if points else None
    if reads:
     need(reads['available'] and reads['sink']==dag['sink'] and reads['virtualDaa']==dag['virtualDaaScore']
      and sorted(v['outpoint'] for v in reads['outpoints'])==sorted(points),'native exact paid funding source differs')
     for row in reads['outpoints']:need(row['present'],'paid funding input is not currently unspent');b.public_coin(row,selected)
    need(c['audit'].request(peer,'getBlockDagInfo')==dag,'paid native source moved during fee review')
    public.append({'publicInputs':selected,'nativeReads':reads})
  need(all(row==public[0] for row in public),'four native fee/public inputs differ')
  after=owner.capture(c,require_synced=True)
  need(all(before[key]==after[key] for key in ('checkpoint','clock','processes')) and g.pool_state(c,w)==native,'source/process/clock/mempool changed during read-only paid review')
  owner.preserve(before['protected'],after['protected'])
  need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==E and not a.out.exists(),'new direct EV output required');a.out.mkdir(mode=0o700)
  fees=save(a.out/'native-fee-review.json',{'schema':'same-claim-native-paid-group-fee-review-v1',
   'helper':{'path':str(Path(__file__).resolve()),'sha256':sha(Path(__file__).resolve())},
   'controller':{'path':str(CONTROLLER),'sha256':CONTROLLER_SHA},'source':before['checkpoint'],'group':group,
   'runtimeContext':refs['runtime_context'],'workerScope':refs['worker_scope'],'observerScope':refs['observer_scope'],
   'exactGroupFeesSompi':{txid:native['pool'][txid]['fee'] for txid in ids},'totalFeeSompi':total,
   'maximumTotalFeeSompi':a.maximum_group_fee_sompi,'exactEnvelopeFeeOnly':True,
   'fourPublicInputProofs':public,'otherPendingRequireSeparateScopeReview':sorted(set(native['pool'])-set(ids)),
   'before':save(a.out/'before.json',before),'after':save(a.out/'after.json',after),'runtimeOperations':0,'helperSignatures':0,'helperSubmissions':0})
  minimum=a.minimum_children if a.minimum_children is not None else (3 if new else 1)
  transactions=[{'txid':txid,'kind':'native-paid-'+a.kind,'feeSompi':native['pool'][txid]['fee'],
    'publicEvidence':[refs['stage'],refs['observer_receipt'],refs['job'],fees]} for txid in ids]
  plan={'schema':'same-claim-native-paid-group-advance-plan-v1','purpose':'Exact native same-Claim '+(a.kind if new else 'retained proof-tail continuation'),
   'runtimeContext':refs['runtime_context'],'parent':{key:before['checkpoint'][key] for key in ('block','blue','daa')},
   'mode':'transactions' if new else 'empty','children':a.maximum_children,'minimumChildren':minimum,'beforeBlue':scope['beforeBlue'],'beforeDaa':scope['beforeDaa'],
   'stopAtDaa':None,'maxWallSeconds':a.max_wall_seconds,'transactions':transactions,'addresses':addresses,
   'boundsEvidence':[refs['worker_scope'],fees],'queriesBefore':[],'queriesEach':[],'queriesAfter':[],
   'workerScope':refs['worker_scope'],'stopAtSuccessor':True,'observerScope':refs['observer_scope'],'group':group,'previousOperation':refs['previous_operation']}
  x.validate_plan(plan,g,b);result=save(a.out/'plan.json',plan)
  print(json.dumps({'plan':result,'nativeFeeReview':fees,'totalFeeSompi':total,'runtimeOperations':0}),flush=True)
if __name__=='__main__':main()
