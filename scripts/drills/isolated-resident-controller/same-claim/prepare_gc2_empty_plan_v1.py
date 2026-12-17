#!/opt/homebrew/bin/python3
"""Build one bounded empty future-worker plan from an actual immutable native scope.
Evidence-only: no native calls, process control, signing, or authority creation.
"""
from __future__ import annotations
import argparse,hashlib,json,os
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
SCOPE={'path':str(EV/'prepare_native_worker_scope_gc2_v1.py'),'sha256':'e8fb865901636d9c7687c4058191501b26dcc148bc91458939f49e9b381bdfbe'}
PACER={'path':str(EV/'advance_same_claim_workers_gc2_v1.py'),'sha256':'8e50ecd7837ec79cba14953370d76c0da988a6493390f376d8a40595cbae77a3'}
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(item):
 need(set(item)=={'path','sha256'},'exact immutable reference required');p=Path(item['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve()==p and sha(p)==item['sha256'],'changed/noncanonical source')
 return p
def save(p,value):
 need(p.is_absolute() and p.parent.resolve()==EV and not p.exists(),'new direct EV output required')
 with p.open('x') as f:json.dump(value,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def main():
 p=argparse.ArgumentParser(description=__doc__)
 p.add_argument('--worker-scope',type=Path,required=True);p.add_argument('--worker-scope-sha256',required=True)
 p.add_argument('--purpose',required=True);p.add_argument('--minimum-children',type=int,required=True)
 p.add_argument('--maximum-children',type=int,required=True);p.add_argument('--stop-at-daa',type=int)
 p.add_argument('--max-wall-seconds',type=int,default=7200);p.add_argument('--out',type=Path,required=True)
 a=p.parse_args();os.umask(0o077)
 scope_ref={'path':str(a.worker_scope),'sha256':a.worker_scope_sha256}
 s=json.loads(checked(scope_ref).read_bytes());checked(SCOPE);checked(PACER)
 need(s['schema']=='same-claim-native-worker-gc2-scope-v1' and s['status']=='PREPARED_NOT_ADVANCED'
      and s['helper']==SCOPE and s['allowedLocalPaidPackets'] is False,'actual typed future scope required')
 head=s['source'];parent={k:head[k] for k in ('block','blue','daa')}
 need(1<=a.minimum_children<=a.maximum_children<=256,'finite1..256 native children required')
 need(parent['blue']+a.maximum_children<s['beforeBlue'] and parent['daa']<s['beforeDaa'],'maximum budget reaches source bound')
 need(a.stop_at_daa is None or parent['daa']<a.stop_at_daa<s['beforeDaa'],'actual DAA target must be inside source bounds')
 need(1<=len(a.purpose)<=500 and 30<=a.max_wall_seconds<=7200,'explicit bounded purpose/time required')
 checked(s['runtimeContext']);checked(s['sourceEvidence'])
 value={'schema':'same-claim-native-worker-future-advance-plan-v1','purpose':a.purpose,
  'runtimeContext':s['runtimeContext'],'parent':parent,'mode':'empty','children':a.maximum_children,
  'minimumChildren':a.minimum_children,'beforeBlue':s['beforeBlue'],'beforeDaa':s['beforeDaa'],
  'stopAtDaa':a.stop_at_daa,'stopAtSuccessor':True,'maxWallSeconds':a.max_wall_seconds,
  'transactions':[],'addresses':sorted({r['payerAddress'] for r in s['fees']+s['gc2Groups']}),
  'boundsEvidence':[scope_ref,s['sourceEvidence']],'queriesBefore':[],'queriesEach':[],'queriesAfter':[],
  'workerScope':scope_ref}
 plan=save(a.out,value)
 receipt=save(a.out.with_suffix('.preparation.json'),{'schema':'same-claim-future-empty-plan-preparation-v1',
  'helper':ref(Path(__file__).resolve()),'plan':plan,'workerScope':scope_ref,'pacer':PACER,'source':head,
  'scopeIsNotPermissionToMine':True,'next':'root must run future pacer review and execute against this same actual parent',
  'nativeCalls':0,'privateKeyReads':0,'signatures':0,'processChanges':0,'clockWrites':0})
 print(json.dumps({'plan':plan,'preparation':receipt,'source':head},indent=2))
if __name__=='__main__':main()
