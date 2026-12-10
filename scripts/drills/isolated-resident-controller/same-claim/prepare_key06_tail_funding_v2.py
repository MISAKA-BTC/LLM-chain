#!/opt/homebrew/bin/python3
"""Public native KEY06 fee review from four exact unassigned pool changes.
Creates EV grants/local allocation ledger. No seed reads, signatures, submissions,
clock/fleet writes, or guessed successor identities. Root invokes actual native queries.
"""
from __future__ import annotations
import argparse,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
HISTORY_OWNER=E/'restart_same_claim_cohort_locks_v6.py';HISTORY_OWNER_SHA='522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86'
PREVIOUS_OWNER=E/'restart_same_claim_gc2_v2.py';PREVIOUS_OWNER_SHA='4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'
OWNER=E/'restart_same_claim_gc2_v3.py';OWNER_SHA='fc377d72d821555eb3dad193e28226f4bffcb83e0a266196f386558497e44401'
COHORT=E/'same_claim_cohorts.py';COHORT_SHA='3321ecb02222e04fba01e69d17ff8b9d29da918c12ee18721e7d78bad856f333'
GRANTS=E/'same_claim_orchestrator.py';GRANTS_SHA='b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8'
FEES={'ordinary_fee_coordinator.py':'14f0d0e068374c0386a2097f6705937b8c99e849942f61ff8f0e02e2d64f081d',
 'ordinary_fee_coordinator_future_v1.py':'e5e2acfeb22f87fe53e617ba70fdc73b4e9c24a9c0acf76357967d7e802a7dc9',
 'ordinary_fee_coordinator_future_v2.py':'b0b64fa5232a21897292db78c7818de087d1ef01ed2a5b9d597e313b1f38213a'}
CAP=5000000

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact public reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical reference')
 return p
def read(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with p.open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module(path,digest,name):
 checked({'path':str(path),'sha256':digest});spec=importlib.util.spec_from_file_location(name,path)
 m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def token(v):return v['transactionId']+':'+str(v['index'])

def context_chain(current,original):
 """Reference-only ancestry; the pinned current owner authenticates each record."""
 rows=[];seen=set()
 for _ in range(64):
  path=checked(current);identity=(str(path),current['sha256'])
  need(identity not in seen,'cyclic runtime ancestry');seen.add(identity)
  value=read(path);need(isinstance(value,dict),'runtime context must be an object')
  rows.append({'reference':current,'value':value})
  if current==original:return rows
  need(value.get('schema')=='same-claim-current-runtime-context-v1',
       'current runtime does not descend from original physical funding context')
  need(isinstance(value.get('predecessorContext'),dict),'runtime predecessor reference missing')
  current=value['predecessorContext']
 raise RuntimeError('bounded authenticated runtime ancestry required')

def runtime_lineage(ctx,plan,fee):
 """Preserve an exact v6 or post-capacity typed physical history owner.

 The current owner validates actual immutable transitions and delegates original
 v6 records to the unchanged historical parser. A JSON chain alone is no proof.
 """
 legacy_ref={'path':str(HISTORY_OWNER),'sha256':HISTORY_OWNER_SHA}
 runtime_ref={'path':str(OWNER),'sha256':OWNER_SHA}
 previous_ref={'path':str(PREVIOUS_OWNER),'sha256':PREVIOUS_OWNER_SHA}
 history_ref=plan['runtimeHelper']
 need(history_ref in (legacy_ref,previous_ref,runtime_ref),'physical plan has an unknown exact history owner')
 checked(legacy_ref);checked(previous_ref);checked(runtime_ref)
 initial=plan['initialRuntimeContext'];checked(initial)
 initial_config=read(checked(plan['initialContext']))
 need(isinstance(initial_config,dict) and initial_config.get('schema')=='same-claim-cohort-config-v1'
      and initial_config.get('runtimeContext')==initial and initial_config.get('genesis')==ctx.genesis,
      'original physical configuration/runtime binding differs')
 owner,c=fee.runtime(ctx,runtime_ref)
 need(owner.LEGACY_OWNER==HISTORY_OWNER and owner.LEGACY_OWNER_SHA==HISTORY_OWNER_SHA,
      'current typed owner does not retain the exact historical v6 parser')
 need(owner.PREVIOUS_GC2_OWNER==PREVIOUS_OWNER and owner.PREVIOUS_GC2_OWNER_SHA==PREVIOUS_OWNER_SHA,
      'current typed owner does not retain the exact previous gc2-v2 parser')
 need(c['contextRef']==ctx.c['runtimeContext'],'current runtime returned another context')
 history=owner.current_context(initial)
 need(history['contextRef']==initial,'historical runtime returned another context')
 for field in ('candidate','candidateValue','sourceProvenance','nodeBinary','cliBinary','initialOwnerRecovery','startupRequirements'):
  need(c[field]==history[field],'current capacity changed physical history identity: '+field)
 need(c.get('installedCapacity') is not None and c.get('installedCapacity')==ctx.c.get('capacity'),
      'KEY06 requires actual installed capacity and matching current configuration')
 capacity_helper={'path':str(owner.CAPACITY_RETRY),'sha256':owner.CAPACITY_RETRY_SHA}
 need(owner.CAPACITY_RETRY==E/'activate_same_claim_capacity_locks_v7.py'
      and c.get('capacityHelper')==capacity_helper and c.get('contextOwner')==legacy_ref,
      'capacity proof belongs to another typed helper/owner')
 checked(c['installedCapacity']);checked(capacity_helper);checked(c['capacityPreparation'])
 chain=context_chain(ctx.c['runtimeContext'],c['initialOwnerRecovery'])
 positions=[i for i,row in enumerate(chain) if row['reference']==initial]
 need(len(positions)==1,'current runtime does not descend from original physical funding context')
 physical_index=positions[0]
 adopted=[row for row in chain if row['value'].get('contextKind')=='capacity']
 need(len(adopted)==1,'one exact typed capacity adoption is required in current native ancestry')
 value=adopted[0]['value']
 need(value.get('contextOwner')==legacy_ref and value.get('capacityHelper')==capacity_helper
      and value.get('installedCapacity')==c['installedCapacity']
      and value.get('capacityPreparation')==c['capacityPreparation'],
      'retained capacity context differs from authenticated current installation')
 capacity_index=next(i for i,row in enumerate(chain) if row is adopted[0])
 if history_ref==legacy_ref:
  need(history.get('installedCapacity') is None and capacity_index<physical_index,
       'original v6 physical history must precede the actual capacity adoption')
  history_mode='pre-capacity-v6'
 else:
  need(history_ref in (previous_ref,runtime_ref) and capacity_index>=physical_index
       and all(history.get(k)==c.get(k) for k in ('installedCapacity','capacityHelper','capacityPreparation','contextOwner')),
       'typed post-capacity physical history changed or predates its original installed capacity')
  history_mode='already-capacity-previous-gc2-v2' if history_ref==previous_ref else 'already-capacity-current-owner'
 proof={'schema':'same-claim-key06-tail-runtime-lineage-v1',
  'historyRuntimeHelper':history_ref,'historyRuntimeContext':initial,'historyCohortConfig':plan['initialContext'],
  'historyMode':history_mode,'historicalV6Parser':legacy_ref,'previousGc2Parser':previous_ref,
  'physicalContextPosition':physical_index,
  'currentRuntimeHelper':runtime_ref,'currentRuntimeContext':ctx.c['runtimeContext'],
  'candidate':c['candidate'],'initialOwnerRecovery':c['initialOwnerRecovery'],
  'sourceProvenance':c['sourceProvenance'],'installedCapacity':c['installedCapacity'],
  'capacityHelper':capacity_helper,'capacityPreparation':c['capacityPreparation'],
  'capacityExecutionContextOwner':c['contextOwner'],
  'capacityContext':adopted[0]['reference'],'contextChain':[row['reference'] for row in chain],
  'physicalPlanRuntimeHelperPreserved':True,'historicalAndCurrentOwnersAreSeparate':history_ref!=runtime_ref}
 return owner,c,runtime_ref,proof

def main():
 p=argparse.ArgumentParser(description=__doc__)
 p.add_argument('--cohort-config',type=Path,required=True);p.add_argument('--physical',type=Path,required=True)
 p.add_argument('--physical-sha256',required=True);p.add_argument('--out',type=Path,required=True)
 a=p.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin' and sys.version_info>=(3,11),'authorized unoptimized Mac required')
 sys.path.insert(0,str(E));cohort=module(COHORT,COHORT_SHA,'key06_tail_cohort');grants=module(GRANTS,GRANTS_SHA,'key06_tail_grants')
 ctx=cohort.CohortContext(a.cohort_config)
 physical_ref={'path':str(a.physical),'sha256':a.physical_sha256};physical=read(checked(physical_ref))
 need(physical['schema']=='same-claim-physical-fee-coins-v1' and physical['kind']=='cohort'
      and physical['genesis']==ctx.genesis and physical['allFourNativeSelectedAcceptance'] is True,'completed actual cohort physical receipt required')
 plan_ref=physical['plan'];plan=read(checked(plan_ref));plan['_ref']=plan_ref
 helpers=[v for v in plan['dependencies'] if Path(v['path']).name in FEES]
 need(len(helpers)==1 and helpers[0]=={'path':str(E/Path(helpers[0]['path']).name),'sha256':FEES[Path(helpers[0]['path']).name]},
      'physical plan has no exact reviewed fee coordinator')
 fee=module(checked(helpers[0]),helpers[0]['sha256'],'key06_tail_fees');fee.check_plan(plan,ctx)
 need(fee.checked_physical(plan,physical_ref)==physical,'physical funding history differs')
 state=fee.progress(plan)
 need(physical['unassignedPoolChanges']==state['tails'] and physical['treasuryChange']==state['treasury'],
      'unassigned changes differ from actual accepted send history')
 need(len(state['leaves'])==61 and set(state['tails'])=={'holder1','holder2','holder3','holder4'},'exact four complete cohort pools required')
 leaves={token(v['coin']['outpoint']) for v in state['leaves']};points={token(v['outpoint']) for v in state['tails'].values()}
 need(len(leaves)==61 and len(points)==4 and not points.intersection(leaves),'KEY06 tails overlap protected61 leaves')
 owner,c,runtime_ref,lineage=runtime_lineage(ctx,plan,fee)
 need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==E and not a.out.exists(),'new direct EV output required')
 with ExitStack() as locks:
  for path in (owner.REPO/'target/.palw-native-validation.lock',owner.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(24719239750);c['driver'].scan_operators(c['recovery'])
  before=fee.held(ctx,owner,c,empty=True);head=before['checkpoint']
  guard,protection=fee.protected();need(not points.intersection(guard),'KEY06 tail already allocated to another retained duty')
  with ctx.peers() as peers:
   snapshot,rows=ctx.snapshot(peers,True);need(snapshot['fleet']['checkpoint']==head,'native successor source moved')
   cal=snapshot['calendar'];selected=cal.get('selectedSuccessor')
   need(selected is not None and physical['number']==cal['epoch']+1,'pool label differs from actual selected successor generation')
   assignment=selected['assignment'];grants.h64(assignment)
   need([v['seat'] for v in selected['seats']]==[0,1,2,3],'native successor seat order differs')
   for seat in range(4):
    identity=bytes.fromhex(assignment)+bytes([seat])
    need(rows.get(b'TB1/common-role/keys/v1/'+identity) is None and rows.get(b'TB1SCN01'+identity) is None,
         'KEY06 already partly accepted; reuse retained grants and receipts, do not allocate again')
   directory=ctx.root/'cohorts'/assignment
   need(not (directory/'key06.commands.json').exists(),'retained KEY06 commands already own this successor')
   ledger_dir=ctx.root/'funding-ledger';ledger=ledger_dir/('key06-'+assignment+'.json')
   need(not ledger.exists(),'this successor already has locally allocated KEY06 inputs')
   a.out.mkdir(mode=0o700)
   before_ref=save(a.out/'before.json',before);quotes=[];seats=[];tail_sources=[]
   for seat in range(4):
    n=seat+1;name='holder'+str(n);holder=next(v for v in ctx.c['holders'] if v['node']==n)
    identity=plan['identities'][name];coin=state['tails'][name];u=coin['utxoEntry'];point=token(coin['outpoint'])
    need(all(identity[k]==v for k,v in [('address',holder['feeAddress']),('script',holder['feeScriptPublicKey']),('keyPath',holder['feeKeyPath']),('node',n)]),
         'native holder public fee identity changed')
    need(coin['address']==identity['address'] and u['scriptPublicKey']==identity['script'] and u['isCoinbase'] is False
         and type(u['amount']) is int and u['amount']>CAP,'tail is not a separate positive ordinary holder-owned coin')
    native=[]
    for peer in peers:
     live=peer.call('getUtxosByAddresses',{'addresses':[identity['address']]})['entries']
     need(coin in live,'exact unassigned tail is no longer unspent on all4')
     bond=peer.call('getPalwBondDetail',{'bond':point});need(bond['available'] and not bond['found'],'KEY06 tail is a registered Bond')
     native.append({'coin':coin,'bond':bond})
    need(b'G14SOWN2'+bytes.fromhex(coin['outpoint']['transactionId'])+coin['outpoint']['index'].to_bytes(4,'big') not in rows,
         'KEY06 tail is supplier-reserved')
    sources=[]
    for item in state['accepted']:
     accepted=read(checked(item))
     for tx in accepted['transactions']:
      if len(tx['outputs'])>1 and tx['outputs'][1]==coin:sources.append(item)
    need(len(sources)==1,'exact tail lacks one selected accepted-round provenance')
    funding={'coin':coin,'payerSeed':identity['keyPath'],'feeCap':CAP,'sourceEvidence':sources[0]}
    grant_ref=save(a.out/('seat-'+str(seat)+'-grant.json'),grants.grant(funding));answers=[]
    for node in range(1,5):
     answer=ctx.query(node,'mining','review-tb1-key-terms','--pinned-block',head['block'],'--assignment',assignment,'--funding',checked(grant_ref))
     answers.append(answer)
    need(all(v==answers[0] for v in answers),'four exact native KEY06 quotes/proposals differ')
    answer=answers[0];terms=answer['terms'];q=answer['bindingFunding']
    need(answer['pinnedBlock']==head['block'] and answer['assignment']==assignment and answer['defaultSchedule'] is True
         and terms['assignment']==assignment and terms['generation']==cal['epoch']+1 and terms['binding']=='TB1KEY06' and terms['enrolled'] is True,
         'native unsigned KEY06 review changed successor identity/terms')
    need(q['fundingOutpoint']==coin['outpoint'] and q['signatures']==0 and q['fundsCommitted'] is False
         and q['feeCapSompi']==CAP and 0<q['feeSompi']<=CAP and q['changeSompi']==u['amount']-q['feeSompi']>0,
         'native unsigned KEY06 fee quote exceeds the exact tail or cap')
    quotes.append({'seat':seat,'holderNode':n,'grant':grant_ref,'fourPeers':answers,'publicUtxoChecks':native})
    seats.append({'seat':seat,'holderNode':n,'funding':funding});tail_sources.append(sources[0])
   need(all(v['fourPeers'][0]['terms']==quotes[0]['fourPeers'][0]['terms'] and v['fourPeers'][0]['proposalHex']==quotes[0]['fourPeers'][0]['proposalHex'] for v in quotes),
        'four fee grants review different successor contracts')
   need(all(peer.call('getBlockDagInfo')['sink']==head['block'] for peer in peers),'selected source moved during unsigned fee preparation')
  after=fee.exact(ctx,owner,c,before,[]);guard_after,_=fee.protected()
  need(guard_after==guard,'retained fee allocations changed during review')
  owner.preserve(before['protected'],after['protected']);c['driver'].scan_operators(c['recovery'])
  review=save(a.out/'review.json',{'schema':'same-claim-native-key06-tail-fee-review-v1','helper':ref(Path(__file__).resolve()),
   'runtimeHelper':runtime_ref,'runtimeContext':ctx.c['runtimeContext'],'cohortConfig':ref(ctx.path),
   'physicalRuntimeHistory':lineage,
   'candidate':c['candidate'],'physical':physical_ref,'physicalPlan':plan_ref,'feeCoordinator':helpers[0],
   'source':head,'calendar':cal,'selectedSuccessor':selected,'before':before_ref,'after':save(a.out/'after.json',after),
   'tailSources':tail_sources,'quotes':quotes,'retainedProtection':protection,'maximumAllFourFeeSompi':4*CAP,
   'actualAllFourQuotedFeeSompi':sum(v['fourPeers'][0]['bindingFunding']['feeSompi'] for v in quotes),
   'privateKeyReads':0,'signaturesCreated':0,'transactionsSubmitted':0,'clockWrites':0,'fleetWrites':0,
   'allocationOnlyNoNativeFundsCommitted':True,'protected61LeavesUnchanged':True})
  ledger_dir.mkdir(mode=0o700,parents=True,exist_ok=True)
  need(ledger_dir.resolve(strict=True)==ledger_dir and not ledger_dir.is_symlink(),'noncanonical local funding ledger')
  ledger_ref=save(ledger,{'schema':'same-claim-key06-local-allocation-v1','assignment':assignment,'generation':cal['epoch']+1,
   'outpoints':sorted(points),'source':head,'review':review,'physical':physical_ref,'privateBytesRecorded':False,'nativeFundsCommitted':False})
  result=save(a.out/'funding.json',{'schema':'same-claim-native-key06-tail-funding-v1','genesis':ctx.genesis,
   'assignment':assignment,'generation':cal['epoch']+1,'seats':seats,'sourceEvidence':review,'localAllocationLedger':ledger_ref})
  print(json.dumps({'funding':result,'review':review,'localAllocationLedger':ledger_ref,'generation':cal['epoch']+1,
   'privateKeyReads':0,'signaturesCreated':0,'transactionsSubmitted':0}),flush=True)
if __name__=='__main__':main()
