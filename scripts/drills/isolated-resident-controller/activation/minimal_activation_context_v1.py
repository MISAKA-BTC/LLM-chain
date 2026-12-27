#!/usr/bin/env python3
"""Public review/capture/context adapter. Never starts/stops nodes, writes DB,
clock/permit/markers, signs, submits, mines, or reads private keys. Root performs
the separately reviewed restart and two ordinary empty native edges. Only live
four-peer adoption evidence can create an adoption-only runtime context.
"""
from __future__ import annotations
import argparse,copy,hashlib,importlib.util,json,re,sys
from pathlib import Path
from contextlib import closing
ROOT=Path('/Users/wata/Downloads/palw-testnet-work')
EV=ROOT/'rdc-c462-completion-evidence-20261210/pending-autonomous-runtime-activation'
F=ROOT/'mac-devnet-short-court-rolling-three'
SETTLE=ROOT/'rdc-same-claim-settlement-20261210'
PROOF_HELPER={'path':str(SETTLE/'activate_same_claim_capacity_freshness_v3.py'),'sha256':'72f9c637f73e26db8e27f04b7858b7378f5cd0dbe05e3f2b787658bc933a5c88'}
RPC_HELPER={'path':str(ROOT/'mac-devnet-2b67d21d6/scripts/drills/misaka_wrpc_json.py'),'sha256':'abc03536262f13fe812f01b111f8ea7b27fd8fa1d1f2d9c364c31517d94811ad'}
NATIVE_LOCK=str(ROOT/'mac-devnet-2b67d21d6/target/.palw-native-validation.lock')
FLEET_LOCK=str(ROOT/'t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock')
ACTIVATION_KEY=b'gc2/isolated-minimal-activation/v1'
DOMAIN=b'MISAKA/isolated/GC2/minimal-activation/v1'
COINBASE='01'+'00'*19
PLAN_KEYS={'schema','priorOperation','priorLaunch','candidate','qualification','nodeBinary','cliBinary','topologyBefore','topologyAfter','baseProfile','minimalDescriptor','nativeBefore','nativeAfter','clockLineage','protectedEvidence','preflight','boundsEvidence','beforeBlue','beforeDaa','maxWallSeconds'}

def need(ok,why):
 if not ok:raise ValueError(why)
def digest(p):
 h=hashlib.sha256()
 with Path(p).open('rb') as f:
  for b in iter(lambda:f.read(1048576),b''):h.update(b)
 return h.hexdigest()
def ref(p):return {'path':str(Path(p).resolve()),'sha256':digest(p)}
def checked(v):
 need(isinstance(v,dict) and set(v)=={'path','sha256'},'exact public path/SHA reference required')
 p=Path(v['path']);need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve()==p,'canonical regular file required')
 need(not {'keys','journal','db'}&set(p.parts) and p.suffix not in ('.seed','.pem','.key'),'private or live DB path is outside this adapter')
 need(re.fullmatch('[0-9a-f]{64}',v['sha256']) and digest(p)==v['sha256'],'changed public artifact')
 return p
def unique(pairs):
 out={}
 for k,v in pairs:need(k not in out,'duplicate JSON field');out[k]=v
 return out
def decode(raw):return json.loads(raw,object_pairs_hook=unique)
def read(v):
 p=checked(v);need(p.stat().st_size<=128*1024*1024,'public receipt exceeds read bound');return decode(p.read_bytes())
def save(path,value):
 p=Path(path);need(p.is_absolute() and p.parent.resolve()==EV and not p.exists(),'new direct activation evidence file required')
 with p.open('x') as f:json.dump(value,f,indent=2,sort_keys=True);f.write('\n')
 return ref(p)
def module(v,name):
 s=importlib.util.spec_from_file_location(name,checked(v));m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def integer(v):return type(v) is int and 0<=v<2**64-1
def meta(v):return {'genesis':v['genesis'],'params':v['consensusParamsId'],'schedule':v['consensusScheduleId']}
def point(v):return {'block':v['selectedBlock'],'blue':int(v['selectedBlue']),'daa':int(v['selectedDaa'])}
def opt(argv,name,n):
 need(argv.count(name)==1 and not any(x.startswith(name+'=') for x in argv),'one exact option required: '+name)
 i=argv.index(name);out=argv[i+1:i+1+n];need(len(out)==n and all(isinstance(x,str) and x and not x.startswith('--') for x in out),'truncated option');return out

def review_plan(item):
 p=read(item);need(set(p)==PLAN_KEYS and p['schema']=='same-four-minimal-activation-plan-v1','exact Minimal activation plan required')
 for key in ('priorOperation','priorLaunch','candidate','qualification','nodeBinary','cliBinary','topologyBefore','topologyAfter','baseProfile','minimalDescriptor','nativeBefore','nativeAfter','protectedEvidence'):
  checked(p[key])
 q=read(p['qualification']);need(q['schema']=='same-four-minimal-source-qualification-v1' and q['status']=='PASS' and q['publicDeployment'] is False,'actual isolated source qualification required')
 need(all(q[k]==p[k] for k in ('candidate','nodeBinary','cliBinary')),'qualification/binary binding differs');checked(q['gate'])
 prior=read(p['priorOperation']);need(prior['status']=='PASS' and prior['launch']==p['priorLaunch'],'actual prior operation/launch required')
 before=read(p['topologyBefore']);after=read(p['topologyAfter']);want=copy.deepcopy(before)
 need(len(before['node'])==4 and [r['seat'] for r in before['node']]==[1,2,3,4],'ordered same four topology required')
 commands=[]
 for row in want['node']:
  argv=row['argv'];need('--minimal-gc2-activation' not in argv and not any(x.startswith('--minimal-gc2-activation=') for x in argv),'Minimal already configured')
  paid=opt(argv,'--paid-devnet-node',4);base=opt(argv,'--gc2-isolated-profile',2)
  need(base==[p['baseProfile']['path'],p['baseProfile']['sha256']],'base P2 capability changed')
  cap=['--gc2-capacity',*opt(argv,'--gc2-capacity',2)] if '--gc2-capacity' in argv else []
  commands.append([p['nodeBinary']['path'],'--print-paid-devnet-genesis',*paid,'--gc2-isolated-profile',*base,*cap])
  argv.extend(['--minimal-gc2-activation',p['minimalDescriptor']['path'],p['minimalDescriptor']['sha256']])
  if '--archival' not in argv:argv.append('--archival')
 need(after==want and all(c==commands[0] for c in commands),'only exact Minimal/archival topology additions allowed')
 views=[]
 for key,argv in [('nativeBefore',commands[0]),('nativeAfter',commands[0]+['--minimal-gc2-activation',p['minimalDescriptor']['path'],p['minimalDescriptor']['sha256']])]:
  r=read(p[key]);need(r['argv']==argv and r['exit']==0,'actual offline native command/exit differs');views.append(decode(r['stdout']))
 old,new=views;d=read(p['minimalDescriptor']);a=new['minimalGc2Activation']
 need(a['inputPath']==p['minimalDescriptor']['path'] and a['inputSha256']==p['minimalDescriptor']['sha256'],'native parser input differs')
 need(old['genesis']==new['genesis']==d['genesis'] and old['consensusParamsId']==d['prior_params_id'] and old['consensusScheduleId']==d['prior_schedule_id'],'exact native predecessor differs')
 need(old['isolatedGc2']['profileId']==new['isolatedGc2']['profileId']==d['base_profile_id'],'base P2 identity differs')
 need(a['baseProfileId']==d['base_profile_id'] and a['adoptionAnchor']==d['adoption_anchor'] and a['activationDaa']==d['activation_daa'] and not a['publicDeployment'],'native descriptor review differs')
 if not a['archivalRequired']:
  recovery=a['postActivationRecovery']
  need(a['prunedImportSupported'] and a['acceptsPostActivationSnapshot'] and recovery['inventoryVersion']==3 and recovery['requiresLocalFourDbAudit'] and recovery['requiresIndependentPin'] and recovery['requiresFullSuffix'] and recovery['requiresFreshAdoption'] and not recovery['acceptsPeerCheckpoint'],'unrecognized GC2 recovery capability')
 need(new['build']['privateIntegrationConfig'] and new['build']['privateIntegrationClock'],'required native build capabilities missing')
 commit=q['sourceCommit'];built=new['build']['sourceCommit']
 need(re.fullmatch('[0-9a-f]{40}',commit) and built==commit,'native build must embed the exact qualified full commit')
 anchor=d['adoption_anchor'];parent={'block':anchor['block'],'blue':anchor['blue_score'],'daa':anchor['daa_score']}
 need(all(integer(p[k]) for k in ('beforeBlue','beforeDaa','maxWallSeconds')) and p['beforeBlue']>parent['blue']+2 and p['beforeDaa']>d['activation_daa'] and p['maxWallSeconds']>0,'actual finite two-edge bounds required')
 need(p['boundsEvidence'],'bound evidence missing')
 for x in p['boundsEvidence']:checked(x)
 cl=p['clockLineage'];need(set(cl)=={'origin','runRoot','genesis','originMs'} and cl['runRoot']==str(F/'variable-clock') and cl['genesis']==d['genesis'] and cl['originMs']==d['profile']['origin_ms'],'existing clock lineage differs');checked(cl['origin'])
 out={'schema':'same-four-minimal-activation-review-v1','plan':item,'owner':ref(__file__),'activationId':a['activationId'],'minimalProfileId':a['minimalProfileId'],'metadataBefore':meta(old),'metadataAfter':meta(new),'parent':parent,'anchorRoot':anchor['palw_state'],'activationDaa':d['activation_daa'],'clockLineage':cl,'nativeOperations':0,'workerRuntime':None,'readyForResidentMining':False}
 validate_preflight(p,out)
 return out

def validate_preflight(p,r):
 v=read(p['preflight']);need(v['schema']=='same-four-minimal-migration-preflight-v1' and v['status']=='PASS' and v['parent']==r['parent'] and v['metadata']==r['metadataBefore'],'actual pre-migration source review required')
 need(v['immediateConflicts']==[] and all(v[k] is False for k in ('poolCleared','journalCleared','workersSuppressed','oldObligationsRequiredZero')),'empty edges cannot be manufactured by suppressing obligations')
 need(v['nativeEvidence'] and v['publicationReview'],'actual native and immediate publication evidence required')
 publication=read(v['publicationReview']);launch=read(p['priorLaunch'])
 need(publication['schema']=='same-four-minimal-immediate-publication-review-v1' and publication['parent']==r['parent'] and publication['priorLaunch']==p['priorLaunch'] and publication['immediateConflicts']==[],'actual immediate-publication review required')
 need(set(launch['nodeEnvironments'])=={'1','2','3','4'},'actual four-node launch environments required')
 paths=sorted({env['MISAKA_HEARTBEAT_MAD2_PACKET'] for env in launch['nodeEnvironments'].values() if 'MISAKA_HEARTBEAT_MAD2_PACKET' in env})
 need(publication['localPacketPaths']==paths and all(isinstance(x,str) and Path(x).is_absolute() for x in paths),'local packet paths differ from actual launcher; no inferred empty list')
 for x in v['nativeEvidence']+[v['publicationReview']]:checked(x)
 need(len(v['nodes'])==4 and [n['node'] for n in v['nodes']]==[1,2,3,4] and all(n['mempoolEntries']==[] for n in v['nodes']),'all four current pools must be empty')
 # Outstanding Court, future supply, and immature legacy Claims are allowed;
 # their actual retained obligations remain subject to native admission/pins.
 return v

def validate_review(item):
 r=read(item);need(r==review_plan(r['plan']),'review changed or is not reproducible');return r

def controller_inputs(p,r):
 return {'initialParent':r['parent'],'metadataAfter':r['metadataAfter'],'nodeBinary':p['nodeBinary'],'topology':p['topologyAfter'],
  'clockLineage':{'origin':p['clockLineage']['origin'],'runRoot':p['clockLineage']['runRoot']},
  'nativeValidationLock':NATIVE_LOCK,'fleetLock':FLEET_LOCK,'beforeBlue':p['beforeBlue'],'beforeDaa':p['beforeDaa'],
  'maxWallSeconds':p['maxWallSeconds'],'allowedChildren':2,'allowLocalPaidPacket':False,
  'localPacketPaths':read(read(p['preflight'])['publicationReview'])['localPacketPaths']}

def native_view(peer,tip):
 reply=peer.call('getPalwFenceSchedule',{'view':'minimal-resident-state-v1','key':tip})
 need(reply['available'] and reply['found'],'native Minimal observation unavailable')
 v=decode(reply['viewJson']);need(v['readOnly'] is True and v['selectedBlock']==tip,'native post-state owner differs');return v

def capture_restart(plan_ref,review_ref):
 r=validate_review(review_ref);need(r['plan']==plan_ref,'review/plan mismatch');p=read(plan_ref)
 rpc=module(RPC_HELPER,'minimal_activation_wrpc');reports=[]
 for n in range(1,5):
  with closing(rpc.WsRpc(port=38119+n,timeout=90)) as peer:
   before=peer.call('getBlockDagInfo');info=peer.call('getInfo');v=native_view(peer,before['sink'])
   pool=peer.call('getMempoolEntries',{'includeOrphanPool':False,'filterTransactionPool':False})
   need(point(v)==r['parent'] and v['nativePostStateRoot']==r['anchorRoot'],'cold restart changed the exact adoption parent')
   need(meta(v)==r['metadataAfter'] and v['configuredMinimalActivation']==r['activationId'] and v['nativeMinimalActivation'] is None,'configured/retained adoption differs before first child')
   need(pool['mempoolEntries']==[] and info['isSynced'] is True,'restart is not held and natively ready')
   need(peer.call('getBlockDagInfo')==before,'restart capture drift')
   reports.append({'node':n,'peerId':info['p2pId'],'view':v,'mempool':pool})
 need(len({x['peerId'] for x in reports})==4,'four distinct native peers required')
 return {'schema':'same-four-minimal-restart-native-v1','plan':plan_ref,'review':review_ref,'reports':reports,'readOnly':True}

def step_value(plan_ref,review_ref,restart_ref):
 r=validate_review(review_ref);p=read(plan_ref);v=read(restart_ref)
 need(r['plan']==plan_ref and v['schema']=='same-four-minimal-restart-native-v1' and v['plan']==plan_ref and v['review']==review_ref and v['readOnly'] is True,'actual restart capture required')
 need(len(v['reports'])==4 and [n['node'] for n in v['reports']]==[1,2,3,4] and len({n['peerId'] for n in v['reports']})==4,'four restart witnesses required')
 for n in v['reports']:
  q=n['view'];need(point(q)==r['parent'] and meta(q)==r['metadataAfter'] and q['nativePostStateRoot']==r['anchorRoot'] and q['configuredMinimalActivation']==r['activationId'] and q['nativeMinimalActivation'] is None and n['mempool']['mempoolEntries']==[],'restart witness differs')
 return {'schema':'same-four-minimal-activation-step-v1','owner':ref(__file__),'plan':plan_ref,'review':review_ref,'restartObservation':restart_ref,
  'activationId':r['activationId'],'controllerInputs':controller_inputs(p,r),'ordinaryEmptyOnly':True,'workerRuntime':None,'readyForResidentMining':False}

def load_activation_step(item):
 v=read(item);need(v==step_value(v['plan'],v['review'],v['restartObservation']),'invalid or changed activation-only step');return v

def full_empty(block):
 need(block['verboseData']['isChainBlock'] and not block['verboseData']['isHeaderOnly'] and len(block['transactions'])==1 and block['transactions'][0]['subnetworkId']==COINBASE,'unexpected native adoption body; hold without clearing or rollback')

def validate_reports(step,reports,index):
 r=validate_review(step['review']);p=read(step['plan']);need(type(index) is int and index in (1,2),'only the first active and proof child exist in this scope')
 need(len(reports)==4 and [n['node'] for n in reports]==[1,2,3,4] and len({n['peerId'] for n in reports})==4,'four ordered distinct native peers required')
 proof_api=module(PROOF_HELPER,'minimal_activation_existing_aux_proof')
 for field in ('firstChild','history','firstParentProof','proofChild','adoptionProof'):
  need(all(n[field]==reports[0][field] for n in reports),'four-peer proof differs: '+field)
 one=reports[0]['firstChild'];full_empty(one)
 need(one['verboseData']['selectedParentHash']==r['parent']['block'] and one['header']['parentsByLevel'][0]==[r['parent']['block']] and one['header']['blueScore']==r['parent']['blue']+1 and one['header']['daaScore']>=r['activationDaa'],'first active child is not the exact adoption anchor child')
 rows,_=proof_api.proof_rows(reports[0]['firstParentProof'],one)
 need(ACTIVATION_KEY not in rows and one['header']['palwStateRoot']==r['anchorRoot'],'first child did not consume the exact unadopted native parent')
 target=one;hashes=[one['header']['hash']]
 if index==1:need(reports[0]['proofChild'] is None and reports[0]['adoptionProof'] is None,'first-edge proof cannot impersonate a completed two-edge adoption')
 if index==2:
  two=reports[0]['proofChild'];full_empty(two)
  need(two['verboseData']['selectedParentHash']==one['header']['hash'] and two['header']['parentsByLevel'][0]==[one['header']['hash']] and two['header']['blueScore']==one['header']['blueScore']+1 and two['header']['daaScore']>=one['header']['daaScore'],'proof child is not the exact next native child')
  rows,_=proof_api.proof_rows(reports[0]['adoptionProof'],two);raw=rows.get(ACTIVATION_KEY)
  need(raw is not None and hashlib.sha3_512(DOMAIN+raw).hexdigest()==r['activationId'],'first post-state lacks the exact native adopted descriptor')
  target=two;hashes.append(two['header']['hash'])
 history=reports[0]['history'];need(not history['removedChainBlockHashes'] and history['addedChainBlockHashes']==hashes,'selected adoption suffix differs')
 for n in reports:
  v=n['view'];need(point(v)=={'block':target['header']['hash'],'blue':target['header']['blueScore'],'daa':target['header']['daaScore']} and meta(v)==r['metadataAfter'] and v['configuredMinimalActivation']==v['nativeMinimalActivation']==r['activationId'],'native active state differs from configured descriptor')
 need(target['header']['blueScore']<p['beforeBlue'] and target['header']['daaScore']<p['beforeDaa'],'reviewed exclusive bound crossed')
 return {'block':target['header']['hash'],'blue':target['header']['blueScore'],'daa':target['header']['daaScore']}

def verify_activation_edge(step_ref,observation,index):
 """Read-only hook; caller holds the native/fleet locks across its bounded run.
 observation is only {'block': actual selected hash}, never an authority."""
 step=load_activation_step(step_ref);r=validate_review(step['review'])
 need(set(observation)=={'block'} and re.fullmatch('[0-9a-f]{128}',observation['block']) and index in (1,2),'exact observed selected block and edge index required')
 rpc=module(RPC_HELPER,'minimal_activation_edge_wrpc');reports=[]
 for n in range(1,5):
  with closing(rpc.WsRpc(port=38119+n,timeout=90)) as peer:
   before=peer.call('getBlockDagInfo');need(before['sink']==observation['block'],'native selected edge differs')
   info=peer.call('getInfo');need(info['isSynced'] is True,'native peer not synchronized')
   history=peer.call('getVirtualChainFromBlock',{'startHash':r['parent']['block'],'includeAcceptedTransactionIds':False})
   hashes=history['addedChainBlockHashes'];need(not history['removedChainBlockHashes'] and len(hashes)==index,'unexpected selected suffix')
   one=peer.call('getBlock',{'hash':hashes[0],'includeTransactions':True})['block']
   first_proof=peer.call('getPalwStateProof',{'blockHash':hashes[0],'collection':'kernel-aux-v32'})
   two=peer.call('getBlock',{'hash':hashes[1],'includeTransactions':True})['block'] if index==2 else None
   proof=peer.call('getPalwStateProof',{'blockHash':hashes[1],'collection':'kernel-aux-v32'}) if index==2 else None
   v=native_view(peer,observation['block']);need(peer.call('getBlockDagInfo')==before,'edge observation drift')
   reports.append({'node':n,'peerId':info['p2pId'],'firstChild':one,'proofChild':two,'firstParentProof':first_proof,'adoptionProof':proof,'history':history,'view':v})
 checkpoint=validate_reports(step,reports,index)
 return {'schema':'same-four-minimal-activation-edge-proof-v1','step':step_ref,'index':index,'checkpoint':checkpoint,'reports':reports,'readOnly':True,'nativeFourPeerAcceptance':True}

def validate_edge(item,step_ref,index):
 v=read(item);need(v['schema']=='same-four-minimal-activation-edge-proof-v1' and v['step']==step_ref and v['index']==index and v['readOnly'] is True and v['nativeFourPeerAcceptance'] is True,'actual native edge proof required')
 need(v['checkpoint']==validate_reports(load_activation_step(step_ref),v['reports'],index),'edge checkpoint differs');return v

def validate_operation(step,operation_ref):
 op=read(operation_ref);r=validate_review(step['review']);p=read(step['plan'])
 need(op['schema']=='same-four-minimal-activation-operation-v1' and op['status']=='PASS' and op['plan']==step['plan'] and op['review']==step['review'] and op['restartObservation']==step['restartObservation'],'actual root migration operation required')
 need(op['originBefore']==op['originAfter']==p['clockLineage']['origin'],'clock origin changed')
 need(all(op[k]==0 for k in ('helperClockWrites','signatures','submissions','databaseCopies','poolClears','journalClears')) and op['automaticRollback'] is False and op['forcedWorkerSuppression'] is False,'operation exceeds initial migration scope')
 need(op['selectedChildren']==2 and op['newBlocks']==2,'two ordinary native selected edges required')
 for key in ('launch','processProof','protectedBefore','protectedAfter'):checked(op[key])
 need(op['protectedBefore']==p['protectedEvidence'],'protected before receipt differs')
 old=read(op['protectedBefore']);new=read(op['protectedAfter'])
 need(old['retainedInputs']==new['retainedInputs'] and old['keysAndJournals']==new['keysAndJournals'],'existing inputs/keys/journals changed')
 need(old['directories']==new['directories'],'same-four directory ownership changed')
 expected=[str(F/f'node-{i}'/kind) for i in range(1,5) for kind in ('db','journal')]
 need([x['path'] for x in old['directories']]==expected and all(integer(x['device']) and integer(x['inode']) and x['inode']>0 for x in old['directories']),'exact same-four directory identity required')
 processes=read(op['processProof']);need(len(processes['nodes'])==4 and len({x['pid'] for x in processes['nodes']})==4,'four actual native processes required')
 for n,x in enumerate(processes['nodes'],1):
  need(x['node']==n and x['mappedExecutable']==p['nodeBinary']['path'] and x['binarySha256']==p['nodeBinary']['sha256'],'actual new executable mapping differs')
 markers=op['markerTransitions'];need(len(markers)==4 and [x['node'] for x in markers]==[1,2,3,4],'four native marker intents required')
 for item in markers:
  m=read(item['intent']);pins=m['pins']
  need(m['version']==1 and pins['activation']==r['activationId'] and pins['genesis']==r['metadataAfter']['genesis'],'native marker identity differs')
  need(pins['priorParams']==r['metadataBefore']['params'] and pins['priorSchedule']==r['metadataBefore']['schedule'] and pins['nextParams']==r['metadataAfter']['params'] and pins['nextSchedule']==r['metadataAfter']['schedule'] and pins['priorIdentity']==pins['nextIdentity']==read(p['minimalDescriptor'])['prior_identity_id'],'marker predecessor differs')
  for name in ('prior','next'):need(hashlib.sha256(m[name+'Marker'].encode()).hexdigest()==m[name+'MarkerSha256'],'immutable marker endpoint bytes differ')
  need(checked(item['currentMarker']).read_bytes()==m['nextMarker'].encode(),'current native marker is not the recorded next endpoint')
 return op

def context_value(step_ref,operation_ref,first_ref,proof_ref):
 step=load_activation_step(step_ref);r=validate_review(step['review']);p=read(step['plan']);op=validate_operation(step,operation_ref)
 first=validate_edge(first_ref,step_ref,1);proof=validate_edge(proof_ref,step_ref,2)
 need(first['reports'][0]['firstChild']==proof['reports'][0]['firstChild'] and op['firstChild']==first['checkpoint'] and op['proofChild']==proof['checkpoint'],'operation/native accepted suffix differs')
 return {'schema':'same-four-minimal-runtime-context-v1','contextKind':'minimal-activation','owner':ref(__file__),
  'step':step_ref,'operation':operation_ref,'firstChildProof':first_ref,'nativeAdoptionProof':proof_ref,
  'priorOperation':p['priorOperation'],'candidate':p['candidate'],'nodeBinary':p['nodeBinary'],'cliBinary':p['cliBinary'],
  'topology':p['topologyAfter'],'baseProfile':p['baseProfile'],'minimalDescriptor':p['minimalDescriptor'],
  'activationId':r['activationId'],'minimalProfileId':r['minimalProfileId'],'metadataBefore':r['metadataBefore'],'metadataAfter':r['metadataAfter'],
  'clockLineage':p['clockLineage'],'firstChild':first['checkpoint'],'proofChild':proof['checkpoint'],'launcher':op['launch'],
  'protectedEvidence':op['protectedAfter'],'workerRuntime':None,'readyForResidentMining':False}

def load_context(item):
 v=read(item);need(v==context_value(v['step'],v['operation'],v['firstChildProof'],v['nativeAdoptionProof']),'context lacks actual native adoption/proof lineage');return v

def locks():
 from contextlib import ExitStack
 import fcntl
 stack=ExitStack()
 try:
  for path in (NATIVE_LOCK,FLEET_LOCK):
   f=stack.enter_context(open(path,'r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  return stack
 except BaseException:
  stack.close();raise

def main():
 ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('mode',choices=('review','capture-restart','mint-context'))
 for name in ('plan','review','step','operation','first-proof'):ap.add_argument('--'+name);ap.add_argument('--'+name+'-sha256')
 ap.add_argument('--proof-block');ap.add_argument('--out',required=True);a=ap.parse_args()
 def arg(name):
  key=name.replace('-','_');v={'path':getattr(a,key),'sha256':getattr(a,key+'_sha256')};checked(v);return v
 if a.mode=='review':print(json.dumps(save(a.out,review_plan(arg('plan')))));return
 with locks():
  if a.mode=='capture-restart':
   plan=arg('plan');review=arg('review');out=Path(a.out)
   capture=save(str(out.with_name(out.stem+'-native.json')),capture_restart(plan,review))
   print(json.dumps(save(out,step_value(plan,review,capture))))
  else:
   step=arg('step');operation=arg('operation');first=arg('first-proof');out=Path(a.out)
   value=verify_activation_edge(step,{'block':a.proof_block},2)
   proof=save(str(out.with_name(out.stem+'-native-proof.json')),value)
   print(json.dumps(save(out,context_value(step,operation,first,proof))))
if __name__=='__main__':main()
