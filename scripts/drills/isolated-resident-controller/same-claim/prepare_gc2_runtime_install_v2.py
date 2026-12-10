#!/opt/homebrew/bin/python3
"""Prepare an exact read-only GC2 install plan from the actual funded native job.

No signing, transaction submission, process operation, mining, clock change, or
private key read. The new runtime helper must separately review and execute the
concrete plan. Original exchange and release clocks supply exclusive bounds.
"""
from __future__ import annotations
import argparse,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack,closing
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
OWNER=EV/'restart_same_claim_gc2_v2.py';OWNER_SHA='4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'

def owner():
 with OWNER.open('rb') as f:digest=hashlib.file_digest(f,'sha256').hexdigest()
 if digest!=OWNER_SHA:raise RuntimeError('new native runtime helper changed')
 s=importlib.util.spec_from_file_location('gc2_install_plan_runtime',OWNER);m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m

def main():
 ap=argparse.ArgumentParser(description=__doc__)
 for name in ('runtime-context','stage','job','series-config','runtime-review'):
  ap.add_argument('--'+name,type=Path,required=name!='runtime-review');ap.add_argument('--'+name+'-sha256',required=name!='runtime-review')
 ap.add_argument('--max-reopen-seconds',type=int,default=180);ap.add_argument('--operation-directory',type=Path,required=True)
 ap.add_argument('--out',type=Path,required=True);a=ap.parse_args();os.umask(0o077)
 if not (__debug__ and sys.platform=='darwin' and sys.version_info>=(3,11)):raise RuntimeError('authorized Mac Python3.11+ required')
 o=owner();native=o.install_module();g,w,reader=native.modules()
 reference=lambda name:{'path':str(getattr(a,name)),'sha256':getattr(a,name+'_sha256')}
 context=reference('runtime_context');c=o.current_context(context);stage_ref=reference('stage');job_ref=reference('job');config_ref=reference('series_config')
 stage=o.load(o.checked(stage_ref));job=o.load(o.checked(job_ref));o.checked(config_ref)
 runtime_ref=None
 if a.runtime_review is not None:
  o.need(a.runtime_review_sha256,'exact native runtime review digest required');runtime_ref=reference('runtime_review');o.checked(runtime_ref)
 o.need(a.out!=a.operation_directory,'plan evidence and prospective runtime operation must be separate')
 with ExitStack() as locks:
  for path in (o.REPO/'target/.palw-native-validation.lock',o.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(o.FLOOR);c['driver'].scan_operators(c['recovery'])
  if c.get('gc2Installation',{}).get('stage')==stage_ref:
   print(json.dumps({'state':'already-installed','currentContext':context,'installation':c['gc2Installation'],'runtimeOperations':0}));return
  before=o.capture(c,require_synced=True);o.preserve(c['protectedTrees'],before['protected']);head=before['checkpoint'];proofs=[]
  for n in range(1,5):
   with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
    dag=c['audit'].request(peer,'getBlockDagInfo');o.need(dag['sink']==head['block'],'native plan source moved')
    proofs.append(c['audit'].request(peer,'getPalwStateProof',{'blockHash':head['block'],'collection':'kernel-aux-v32'}))
    o.need(c['audit'].request(peer,'getBlockDagInfo')==dag,'native source drift during read-only plan preparation')
  rows=native.authenticated_rows(proofs,head,reader);contract=g.source_contract(rows,stage['selectedFunding']['reservation'])
  p={'schema':'same-claim-gc2-runtime-install-plan-v1','operation':'install-gc2','context':context,
     'parent':{k:head[k] for k in ('block','blue','daa')},'operationDirectory':str(a.operation_directory),
     'gc2Stage':stage_ref,'job':job_ref,'seriesConfig':config_ref,'runtimeReview':runtime_ref,
     'boundsEvidence':[stage_ref,job_ref,o.ref(a.job.parent/'opening-bounds.json'),job['temporalAdmission']],
     'beforeBlue':contract['exchangeFromBlue'],'beforeDaa':min(contract['round']['releaseFromDaa'],contract['round']['deadlineExclusiveDaa'],job['expiry']),
     'maxReopenSeconds':a.max_reopen_seconds}
  o.validate_gc2_plan(p);plan_ref=o.predicted(a.out/'plan.json',p)
  inputs=o.gc2_review_inputs(c,p,plan_ref)
  o.newdir(a.out);actual=o.save(a.out/'plan.json',p);o.need(actual==plan_ref,'exact prepared plan serialization differs')
  receipt=o.save(a.out/'preparation.json',{'schema':'same-claim-gc2-runtime-install-preparation-v1',
     'helper':o.ref(Path(__file__).resolve()),'runtimeHelper':o.ref(OWNER),'plan':actual,'nativeInputs':inputs,
     'runtimeOperations':0,'privateKeyContentsRecorded':False,'signatures':0,'submissions':0,
     'boundsDerivedFromActualOriginalContract':True,'noBlueDaaConversion':True,'requiresSeparateRuntimeReview':True})
  print(json.dumps({'plan':actual,'preparation':receipt,'runtimeOperations':0,'next':'new runtime helper review, then execute exact reviewed plan'}),flush=True)

if __name__=='__main__':main()
