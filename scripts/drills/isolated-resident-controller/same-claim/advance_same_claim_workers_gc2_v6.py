#!/opt/homebrew/bin/python3
"""Bounded native EXEC/PANEL/ROLE/HCR/CHO pacing from actual selected evidence.
Financial operations retain the reviewed 3..16-child proof-tail algorithm.
Empty maturity intervals are at most256 actual selected edges, with no DAA/blue
conversion. A certified successor ends the scope after exactly two proof children.
Only native workers sign; unknown bytes or missing effects hold without re-signing.
"""
from __future__ import annotations
import argparse,copy,fcntl,hashlib,importlib.util,json,os,re,subprocess,sys,time
from contextlib import ExitStack,closing
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=EV.parent/'mac-devnet-short-court-rolling-three';V=F/'variable-clock'
BASE=EV/'advance_same_claim_current_gc2_v3.py';BASE_SHA='65d67b58f80d10288052d78c72fc7d7b1092ba2cb2624214e72ecffed7108f70'
WIRE=EV/'native_worker_wire.py';WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
PACKETS=EV/'native_worker_packets_future_v1.py';PACKETS_SHA='0720573c0be028dcc4fea57e989eeba07f796232855fe2417e552b68c0c01d1f'
ELIGIBILITY=EV/'native_worker_eligibility_future_v2.py';ELIGIBILITY_SHA='b214b601a996b64f30fe10dbd9a24065f651760f9429c1919a5378cee4a2f354'
SCOPE=EV/'prepare_native_worker_scope_gc2_v4.py';SCOPE_SHA='b0af9bb6e85ac821ead477c1e987b3dfbab9e3ad0a4771ea4ede90014f621728'
RETRY=EV/'pace_to_native_read_retry_v2.py';RETRY_SHA='b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19'
COINBASE='01'+'00'*19
PRODUCER=EV/'native_worker_producer_policy_v2.py';PRODUCER_SHA='6a8b1e33a6bddac7069fb51c3b0bb3f44c817751044b5e7331e1a7f108f65ad1'
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical reference')
 return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module(path,digest,name):
 checked({'path':str(path),'sha256':digest});spec=importlib.util.spec_from_file_location(name,path)
 m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def boot():
 sys.path.insert(0,str(EV))
 return (module(BASE,BASE_SHA,'worker_normal_base'),module(WIRE,WIRE_SHA,'native_worker_wire'),
         module(PACKETS,PACKETS_SHA,'worker_native_packets'))
def token(p):return p['transactionId']+':'+str(p['index'])
def normal_plan(p,b):
 n=copy.deepcopy(p)
 for key in ('workerScope','minimumChildren','stopAtSuccessor'):n.pop(key)
 n['schema']='same-claim-current-normal-advance-plan-v1'
 n['children']=p['children'] if p['mode']=='empty' else p['minimumChildren']
 b.validate_plan(n);return n

def validate_plan(p,b):
 need(set(p)==b.PLAN_KEYS|{'workerScope','minimumChildren','stopAtSuccessor'}
      and p['schema']=='same-claim-native-worker-future-advance-plan-v1','exact future native-worker plan required')
 need(p['stopAtSuccessor'] is True,'actual certified successor must end this old-cohort scope')
 need(type(p['minimumChildren']) is int and type(p['children']) is int,'integer child budgets required')
 if p['mode']=='transactions':
  need(3<=p['minimumChildren']<=p['children']<=16 and p['stopAtDaa'] is None,
       'financial operations retain the finite3..16 proof-tail budget')
 else:
  need(p['mode']=='empty' and 1<=p['minimumChildren']<=p['children']<=256,
       'empty maturity operations require a finite1..256 actual-edge budget')
 normal_plan(p,b)
 need(p['parent']['blue']+p['children']<p['beforeBlue'],'maximum child budget reaches exclusive blue bound')
 return p

GC2=EV/'native_gc2_worker_packets_v2.py';GC2_SHA='597afafaeb40e2f1bd62fcbc7118e148ef34a3d92a1675c6b19a6e31d269ab57'

def gc2_observation_points(c,txs,b,w):
 """Read a serialized same-slot change chain; grant no inclusion authority.

 Only a previously authorized, retained GC2 producer may have a read dependency.
 Ordinary/TB1 batches still use the original independent-input invariant. The
 new consumer must subsequently pass current UTXO, journal, native template and
 later paid-acceptance validation before the operation can report completion.
 """
 inputs=[token(i['previousOutpoint']) for t in txs.values() for i in t['inputs']]
 need(len(inputs)==len(set(inputs)),'transaction set has overlapping funding inputs')
 outputs={txid+':'+str(i):(txid,i) for txid,t in txs.items() for i in range(len(t['outputs']))}
 dependencies=set(inputs)&set(outputs)
 if not dependencies:return b.points_for(txs)
 history=c.get('gc2ReadHistory',{});authorities=c.get('gc2ReadAuthorities',{});primary=c.get('gc2ReadPrimary',{})
 for point in dependencies:
  producer,index=outputs[point];proof=authorities.get(producer)
  need(producer in history and history[producer]==txs[producer] and proof is not None
       and proof['kind']=='native-gc2-worker' and producer in c['actualIncluded']
       and proof['nativeInclusionAuthorizedThisEdge'] is True
       and proof['currentTurnNativeEligibility'] is not None,
       'dependency producer lacks retained actually included GC2 authorization')
  transaction=dict(txs[producer],id=producer)
  need(hashlib.sha256(w.encode(transaction)).hexdigest()==proof['journal']['nativeBorshSha256'],
       'dependency producer bytes differ from native signed journal')
  consumers=[txid for txid,t in txs.items() if any(token(i['previousOutpoint'])==point for i in t['inputs'])]
  need(len(consumers)==1 and consumers[0]!=producer and consumers[0] not in primary,
       'GC2 change cannot authorize a primary ordinary transaction or self-cycle')
  consumer=consumers[0];route=gc2_route(txs[consumer],c['workerScope'],c['gc2Module'])
  need(route is not None and route[0]==proof['packet']['slot']
       and c['workerScope']['gc2Contracts'][route[0]]['reservation']==proof['packet']['reservation'],
       'dependent read crosses native GC2 slot/reservation')
  old=authorities.get(consumer)
  need(old is None or old['kind']=='native-gc2-worker','dependent consumer was an ordinary/TB1 carrier')
 return sorted(set(inputs)|set(outputs))

def gc2_scope_context(c,s,rows,scope,w):
 g=module(GC2,GC2_SHA,'scoped_native_gc2_worker')
 need(s['gc2Parser']=={'path':str(GC2),'sha256':GC2_SHA}
      and s['gc2NativeSources']==g.validate_source(c['candidateValue'],w)
      and len(s['gc2Groups'])==1,'one exact installed native GC2 reservation required')
 old=s['gc2Groups'][0];binding=old['installation']
 group=scope.gc2_installed_group(c,rows,s['source'],s['calendar'],binding['review'],binding['job'],old['payerAddress'],g)
 need(group==old and s['gc2Contracts']=={group['contract']['slot']:group['contract']}
      and s['maximumGc2WorkerTransactions']==group['maximumPayments']
      and s['maximumAllGc2FeeSompi']==group['maximumAllFeeSompi'],
      'GC2 exact installation, contract, or fee ceiling changed')
 proof=load(checked(s['sourceEvidence']));scope.gc2_group_coins(group,proof['publicCoinsByNode'])
 blocks=s['gc2InstallSourceBlocks'];source=group['installation']['source']
 need(len(blocks)==4 and all(v==blocks[0] for v in blocks)
      and blocks[0]['verboseData']['isChainBlock'] and blocks[0]['header']['hash']==source['block']
      and blocks[0]['header']['blueScore']==source['blue'] and blocks[0]['header']['daaScore']==source['daa'],
      'GC2 installation source lacks exact four-node selected history')
 c.update(gc2Module=g,gc2Groups={group['contract']['slot']:group})

def gc2_route(tx,scope,g):
 """Routing hints only. Full bounded native framing/journal checks follow."""
 payload=tx.get('payload');need(isinstance(payload,str) and len(payload)<=131072 and len(payload)%2==0
      and re.fullmatch('[0-9a-f]*',payload) is not None,'noncanonical potential GC2 payload')
 raw=bytes.fromhex(payload);tag=raw[:8];slot=None;round_ref=None;name=None
 if tag in (b'GC2PREP1',b'GC2CLS01',b'GC2CRT01'):
  need(len(raw)>=72,'short GC2 fixed route');slot=raw[8:72].hex()
  name={b'GC2PREP1':'gc2-preparation.packet',b'GC2CLS01':'gc2-close.packet',b'GC2CRT01':'gc2-certificate.packet'}[tag]
 elif tag==b'TB1VSP01':
  need(len(raw)>=145,'short GC2 VSS route');round_ref=raw[8:72].hex()
  d=int.from_bytes(raw[136:140],'big');sender=int.from_bytes(raw[140:144],'big');phase=raw[144]
  need(phase<3 and (phase==2 or len(raw)>=149),'short GC2 VSS destination')
  dst=int.from_bytes(raw[145:149],'big') if phase<2 else 0;name=f'gc2-vss-{d}-{sender}-{phase}-{dst}.packet'
 elif tag==b'TB1RDY01':
  need(len(raw)>=84,'short GC2 Ready route');round_ref=raw[12:76].hex()
  name=f'gc2-ready-{int.from_bytes(raw[76:80],"big")}-{int.from_bytes(raw[80:84],"big")}.packet'
 elif tag==b'GC2FRZ01':
  need(len(raw)>=202,'short GC2 consent route');round_ref=raw[138:202].hex();name='gc2-consent.packet'
 elif tag==b'TB1REL01':
  need(len(raw)>=84,'short GC2 release route');round_ref=raw[20:84].hex();name='gc2-batch.packet'
 else:return None
 if round_ref is not None:
  matches=[key for key,contract in scope['gc2Contracts'].items() if contract['roundRef']==round_ref]
  if not matches:return None
  need(len(matches)==1,'GC2 round matches multiple scoped reservations');slot=matches[0]
 if slot not in scope['gc2Contracts']:return None
 need(name in g.packet_names(),'GC2 route is not one of the installed165 duties')
 return slot,name

def gc2_authorize(c,observed,tx,route,w):
 g=c['gc2Module'];slot,name=route;group=c['gc2Groups'][slot]
 entry=next(v for v in group['entries'] if v['packet']==name);contract=group['contract']
 need(not any(token(i['previousOutpoint']) in c['workerEntries'] for i in tx['inputs']),
      'GC2 carrier consumes a separately scoped TB1 fee input')
 packet=g.inspect(tx,entry,c['workerScope'],observed['templateClocks'][0])
 callbacks={'native_four':native_four,'public_rows':public_rows}
 excluded=tx['id'] in observed['nativeProducerAdmission']['selection']['excludedGc2Ids']
 if excluded:
  source=g.verify_source(c,observed,tx,entry,group,packet,w,callbacks)
  native=None;exclusion=c['producerPolicy'].gc2_exclusion(observed,tx['id'],w)
 else:
  native=g.verify(c,observed,tx,entry,group,packet,w,callbacks);source=native;exclusion=None
 journal=source['journal'];need(journal['feeSompi']==observed['poolFees'][tx['id']],'GC2 envelope differs from exact native pool fee')
 return {'kind':'native-gc2-worker','node':group['node'],'journal':journal,'packet':packet,
  'installation':group['installation'],'sourceSponsorUtxos':source['nativeSponsorUtxos'],
  'currentNativeSourceEligibility':source,'currentTurnNativeEligibility':native,
  'nativeInclusionAuthorizedThisEdge':not excluded,'nativeExclusion':exclusion,
  'absentFromLatestProducerProposal':tx['id'] not in observed['selectedTransactions']}

def gc2_authority_budget(authorizations,scope):
 rows=[v for v in authorizations.values() if v['kind']=='native-gc2-worker']
 identities=[(v['packet']['slot'],v['packet']['packet']) for v in rows]
 need(len(identities)==len(set(identities)) and len(rows)<=scope['maximumGc2WorkerTransactions'],
      'GC2 route repeated or actual signed service count exceeded')
 need(sum(v['journal']['feeSompi'] for v in rows)<=scope['maximumAllGc2FeeSompi'],
      'GC2 original total fee ceiling exceeded')
 for slot,contract in scope['gc2Contracts'].items():
  for stage,limit in enumerate(contract['policy']['stages']):
   selected=[v for v in rows if v['packet']['slot']==slot and v['packet']['stage']==stage]
   need(len(selected)<=limit['units'],'GC2 signed per-stage service quota exceeded')
 return {'namedRoutes':len(identities),'feesSompi':sum(v['journal']['feeSompi'] for v in rows)}

def gc2_spent_change(txid,output_index,issued,included,authorizations,complete):
 """Permit only an actually accepted later GC2 payment to reuse same-slot change."""
 producer=authorizations[txid]
 need(producer['kind']=='native-gc2-worker','ordinary/TB1 output unexpectedly spent')
 point=txid+':'+str(output_index)
 consumers=[(other,t) for other,t in issued.items() if any(token(v['previousOutpoint'])==point for v in t['inputs'])]
 need(len(consumers)==1,'GC2 change lacks one explicit reviewed consumer');other,t=consumers[0]
 consumer=authorizations[other]
 need(consumer['kind']=='native-gc2-worker' and complete.get(other) is True
      and included[other]>included[txid]+1
      and all(consumer['packet'][k]==producer['packet'][k] for k in ('slot','reservation')),
      'GC2 change reused outside its accepted same-reservation lineage')
 output=issued[txid]['outputs'][output_index]
 coins=[v for v in consumer['journal']['inputs'] if token(v['outpoint'])==point]
 need(len(coins)==1 and coins[0]['utxoEntry']['amount']==output['value']
      and coins[0]['utxoEntry']['scriptPublicKey']==output['scriptPublicKey']
      and coins[0]['utxoEntry']['isCoinbase'] is False,'GC2 reused change differs from original output')
 return {'point':point,'consumer':other,'sameReservation':producer['packet']['reservation'],
  'consumerProofTailComplete':True,'nativePaymentProofRequired':True}

def gc2_native_effects(c,final,w,authorizations,included,edges,complete):
 required=[(txid,value) for txid,value in authorizations.items()
           if value['kind']=='native-gc2-worker' and txid in included and complete.get(txid)]
 if not required:return []
 g=c['gc2Module'];source=public_rows(c,final['checkpoint']);effects=[]
 for txid,value in required:
  index=included[txid];need(index+2<len(edges),'GC2 paid proof tail missing')
  edge=load(checked(edges[index]));before=load(checked(edge['before']));after=load(checked(edge['after']))
  next_edge=load(checked(edges[index+1]));accepted=load(checked(next_edge['after']))['checkpoint']
  need(txid in edge['actualTransactions'] and txid in edge['actualTransactionIds']
       and edge['actualTransactions'][txid]==before['nodes'][0]['pool'][txid]
       and before['edgeAuthorizations'][txid]['kind']=='native-gc2-worker'
       and after['checkpoint']['parent']==before['checkpoint']['block'],
       'GC2 source is not its actual authorized native direct child')
  tx=dict(edge['actualTransactions'][txid],id=txid);packet=value['packet'];contract=c['workerScope']['gc2Contracts'][packet['slot']]
  actual=g.accepted_payment(source['rows'],tx,packet,contract,after['checkpoint']['block'],w)
  row=actual['payment'];need(row['accepted']['block']==accepted['block']
      and row['feeSompi']==value['journal']['feeSompi']
      and actual['sourceEvent']['parent']==before['checkpoint']['block'],
      'GC2 paid acceptance, exact pre-source fee or original parent differs')
  block_proofs=[]
  for label,head in (('source',after['checkpoint']),('accepted',accepted)):
   replies,block=selected_block(c,final['checkpoint'],head['block']);native=row[label]
   need(native['block']==head['block'] and native['blue']==head['blue']==block['header']['blueScore']
        and native['daa']==head['daa']==block['header']['daaScore'],'GC2 paid context differs from actual selected header')
   if label=='source':
    matches=[g.canonical_tx(v,w) for v in block['transactions'] if v['subnetworkId']==w.LIFECYCLE]
    matches=[v for v in matches if v['id']==txid]
    need(len(matches)==1 and w.encode(matches[0])==w.encode(tx),'GC2 actual source body differs from signed journal')
   block_proofs.append({'kind':label,'fourNodeReplies':replies})
  history=native_four(c,final['checkpoint'],'getVirtualChainFromBlock',
   {'startHash':before['checkpoint']['block'],'includeAcceptedTransactionIds':True})
  accepting=[v['acceptingBlockHash'] for v in history[0]['acceptedTransactionIds'] if txid in v['acceptedTransactionIds']]
  need(not history[0]['removedChainBlockHashes'] and accepting==[accepted['block']],
       'GC2 fee is not ordinarily accepted exactly once at native paid block')
  effects.append({'txid':txid,'kind':'native-gc2-paid-effect-v1','payment':actual,
   'authenticatedParentState':source['proofReference'],'fourSelectedBlocks':block_proofs,
   'ordinaryFourNodeAcceptance':history,'sameClaimSettlementInferred':False})
 return effects


def scope_context(c,p,b,w,k):
 s=load(checked(p['workerScope']))
 need(s['schema']=='same-claim-native-worker-gc2-scope-v1' and s['status']=='PREPARED_NOT_ADVANCED'
      and s['helper']=={'path':str(SCOPE),'sha256':SCOPE_SHA}
      and s['runtimeHelper']=={'path':str(b.CONTEXT),'sha256':b.CONTEXT_SHA}
      and s['runtimeContext']==p['runtimeContext'] and s['candidate']==c['candidate'],'worker scope runtime lineage differs')
 checked(s['helper']);checked(s['runtimeHelper']);checked(s['cohortConfig']);checked(s['preparationHelper'])
 for item in s['dependencies']:checked(item)
 eligibility=module(ELIGIBILITY,ELIGIBILITY_SHA,'future_worker_eligibility')
 scope=module(SCOPE,SCOPE_SHA,'future_worker_scope')
 source=module(scope.READER,scope.READER_SHA,'future_worker_native_source_reader')
 need(s['producerPolicy']=={'path':str(PRODUCER),'sha256':PRODUCER_SHA}
      and s['packetParser']=={'path':str(PACKETS),'sha256':PACKETS_SHA}
      and s['packetEligibility']=={'path':str(ELIGIBILITY),'sha256':ELIGIBILITY_SHA}
      and s['nativeSources']==eligibility.validate_source(c['candidateValue'],w),'worker codec/native source binding differs')
 need(type(s['calendar']['epoch']) is int and s['calendar']['epoch']>=5
      and s['allowedPurposeOrdinals']==[0,1,2] and s['allowedLocalPaidPackets'] is False
      and s['maximumWorkerTransactions']==61 and s['maximumFeePerWorkerSompi']==700000
      and s['maximumAll61FeeSompi']==42700000,'worker authority exceeds the explicit61-duty budget')
 need(s['beforeBlue']==p['beforeBlue'] and s['beforeDaa']==p['beforeDaa']
      and {name:s['source'][name] for name in ('block','blue','daa')}==p['parent'],'worker scope source/bounds differ')
 evidence=load(checked(s['sourceEvidence']));proofs=[load(checked(r)) for r in s['sourceProofs']]
 need(evidence['before']['checkpoint']==evidence['after']['checkpoint']==s['source']
      and evidence['allFourRowsEqual'] and evidence['allFourPublicCoinsEqual']
      and evidence['allFourNativePreimagesAndCanonicalAuxRootsVerified'] is True
      and s['sourceProof']==s['sourceProofs'][0]
      and evidence['nativeCalendarSourceProofs']==s['sourceProofs'],'native worker source evidence differs')
 proofhead=dict(s['source'],parentStateRoot=s['source']['palwCommitment'])
 rows=scope.authenticated_rows(proofs,proofhead,source)
 need(source.decode_calendar(rows)==s['calendar']
      and k.stage_reservation(rows,s['calendar']['assignment'])==s['stageReservation']
      and k.source_contract(rows,s['calendar'])==s['nativeContract']
      and k.next_guard(s['calendar'],s['stageReservation'],s['source'])==s['nativeBoundaries'],
      'native selected contract differs from prepared scope')
 committed={'point':s['source']['parent'],'root':s['source']['palwCommitment'],'committedBy':s['source']['block']}
 need(s['committedState']==evidence['committedState']==committed,'source parent-state commitment differs')
 certified=scope.certified_successor_opening(rows,s['source'],s['calendar'],s['nativeContract'],s['stageReservation'],k,eligibility)
 need(s['successorBoundary']==scope.boundary_scope(s['source'],s['calendar'],s['nativeContract'],p['beforeBlue'],p['beforeDaa'],certified),
      'successor boundary differs from actual source contract')
 coins=evidence['publicCoinsByNode'];need(len(coins)==4 and all(v==coins[0] for v in coins),'four source fee inventories differ')
 entries={};fee_groups={}
 cohort=module(scope.COHORT,scope.COHORT_SHA,'future_worker_cohort_source')
 for group in s['fees']:
  n=group['node'];need(n in range(1,5) and n not in fee_groups,'duplicate worker node')
  path=checked(group['plan']);need(path==F/f'node-{n}/journal/common-fees-next.json' and group['journal']==str(path.parent),'worker plan/journal path differs')
  fee=load(path);selected=[v for v in fee['entries'] if v['assignment']==s['calendar']['assignment']]
  clean=[{name:v[name] for name in ('assignment','packet','outpoint')} for v in group['entries']]
  need(fee['genesis']==s['source']['genesis'] and fee['maximum_fee_sompi']==700000 and selected==clean,'installed worker fee entries changed')
  need(c['protectedTrees'][str(path.parent)].get(path.name)=={'bytes':path.stat().st_size,'sha256':group['plan']['sha256']},
       'worker fee file is not in the authenticated runtime baseline')
  route=s['holderRoutes'][str(n)];body=rows[b'TB1/common-role/keys/v1/'+bytes.fromhex(s['calendar']['assignment'])+bytes([route['seat']])]
  need(len(body)==3045 and body[260]==route['seat'] and body[261:2853].hex()==route['publicKeyHex'],'worker route changes selected KEY06 key')
  need([v['packet'] for v in group['entries']]==cohort.packet_names(s['calendar'],route['seat'],n),
       'worker packet names differ from the actual selected route')
  for entry in group['entries']:
   need(entry['node']==n and entry['maximumFeeSompi']==700000 and entry['outpoint'] not in entries,'worker fee point reused')
   if entry['sourceCoin'] is not None:
    need(all(entry['sourceCoin'] in values for values in coins)
         and entry['sourceCoin']['address']==group['payerAddress']
         and entry['sourceCoin']['utxoEntry']['scriptPublicKey']==group['payerScriptPublicKey'],'worker source coin differs')
   entries[entry['outpoint']]=(entry,group)
  fee_groups[n]=group
 need(len(entries)==61 and set(fee_groups)==set(range(1,5)),'exact61 named fee slots required')
 c.update(producerPolicy=module(PRODUCER,PRODUCER_SHA,'future_native_producer_policy'),
          workerScope=s,workerEntries=entries,workerGroups=fee_groups,futureScopeModule=scope,
          futureEligibility=eligibility,futureReader=source,futureRowsCache=None,roleFreezeConfirmed=None,
          certifiedForCho=None,fullObservation=False,
          selectedSuccessorConfirmed=copy.deepcopy(s['calendar'].get('selectedSuccessor')))
 gc2_scope_context(c,s,rows,scope,w)
 c.update(gc2ReadHistory={},gc2ReadAuthorities={},gc2ReadPrimary={v['txid']:v for v in p['transactions']})
 c['gc2ObservationPoints']=lambda txs:gc2_observation_points(c,txs,b,w)
 actual=copy.deepcopy(p);actual['addresses']=sorted(set(p['addresses'])|{v['payerAddress'] for v in s['fees']+s['gc2Groups']})
 return actual

def native_four(c,head,method,args):
 result=[]
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   dag=c['audit'].request(peer,'getBlockDagInfo');need(dag['sink']==head['block'],'native review source drift')
   value=c['audit'].request(peer,method,args)
   need(c['audit'].request(peer,'getBlockDagInfo')==dag,'native source drift during read')
   result.append(value)
 need(all(v==result[0] for v in result),'four native replies differ: '+method)
 return result

def pool_state(c,w):
 values=[]
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   dag=c['audit'].request(peer,'getBlockDagInfo')
   entries=c['audit'].request(peer,'getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})['mempoolEntries']
   result={}
   for entry in entries:
    need(entry['is_orphan'] is False,'orphan carrier cannot authorize an edge')
    tx=w.core(entry['transaction']);w.encode(tx)
    need(tx['id'] not in result and type(entry['fee']) is int and entry['fee']>=0,'duplicate/invalid native mempool fee')
    result[tx['id']]={'transaction':tx,'fee':entry['fee']}
   need(c['audit'].request(peer,'getBlockDagInfo')==dag,'selected source drift while reading mempool')
   values.append({'sink':dag['sink'],'virtualDaa':dag['virtualDaaScore'],'pool':result})
 need(all(v==values[0] for v in values),'four native mempools differ')
 return values[0]

def producer_selection_constraints(c,p,observed,w):
 primary=set(c['retainedPrimaryIntents']) if 'retainedPrimaryIntents' in c else {v['txid'] for v in p['transactions']}
 pool=observed['nodes'][0]['pool'];gc2_ids=set()
 for txid,body in pool.items():
  if gc2_route(dict(body,id=txid),c['workerScope'],c['gc2Module']) is not None:
   need(txid not in primary,'native GC2 service cannot be relabeled as an ordinary primary')
   gc2_ids.add(txid)
 required=None
 if observed['templateClocks'][0]['blue']==c['workerScope']['calendar']['rounds'][2]['blue'][5]:
  roles=[]
  for txid,body in pool.items():
   if txid in primary or txid in gc2_ids:continue
   tx=dict(body,id=txid);need(len(tx['inputs'])==1,'unknown worker at exact ROLE close')
   point=token(tx['inputs'][0]['previousOutpoint']);need(point in c['workerEntries'],'unknown fee source at exact ROLE close')
   entry,group=c['workerEntries'][point]
   packet=c['futureEligibility'].k.inspect(tx,entry,c['workerScope'],observed['templateClocks'][0])
   if packet['stage']=='role-close':roles.append(txid)
  need(len(roles)==1,'exact ROLE close requires its actual pending native freeze before proposal collection')
  required=roles[0]
 primary_required=[]
 for group in c.get('nativePaidGroups',[]):
  parsed=group['projection']
  if parsed['kind']=='exec' and observed['templateClocks'][0]['blue']==parsed['exec']['round']['closeBlue']:
   ids=set(parsed['transactionIds'])
   if ids&set(pool):
    need(ids<=set(pool),'partial EXEC group at exact close');primary_required.append(sorted(ids)[0])
 need(len(primary_required)<=1,'multiple EXEC groups at one exact native close')
 return gc2_ids,required,primary_required[0] if primary_required else None

def record_producer_proposal(c,value):
 index=c.get('producerProposalSequence',0)+1;c['producerProposalSequence']=index
 return save(c['evidenceOut']/f'native-producer-proposal-{index:06d}.json',value)

def collect_producer_admission(c,p,observed,w,native):
 index=c.get('producerCoverageSequence',0)+1;c['producerCoverageSequence']=index
 records=[]
 def record(value):
  item=record_producer_proposal(c,value);records.append(item);return item
 source={'schema':'native-worker-producer-coverage-attempt-v1','producer':observed['nativeProducer'],
  'checkpoint':observed['checkpoint'],'clockSha256':observed['clockSha256'],
  'candidateClocks':observed['templateClocks'],'pendingTransactionIds':sorted(observed['nodes'][0]['pool']),
  'policy':{'path':str(PRODUCER),'sha256':PRODUCER_SHA},'receiptProducer':ref(Path(__file__).resolve()),
  'clockWrites':0,'nativeInvocations':0,'signatures':0,'submissions':0,'nativeAcceptanceClaimed':False}
 try:
  gc2_ids,required,primary_required=producer_selection_constraints(c,p,observed,w)
  primary=set(c['retainedPrimaryIntents']) if 'retainedPrimaryIntents' in c else {v['txid'] for v in p['transactions']}
  value=c['producerPolicy'].collect(c,observed,primary,native,w,pool_state,
   gc2_ids=gc2_ids,required_lifecycle=required,paid_groups=c.get('nativePaidGroupDescriptors',[]),
   required_primary=primary_required,record=record)
 except BaseException as error:
  save(c['evidenceOut']/f'native-producer-coverage-{index:06d}-held.json',dict(source,
   status='HOLD_BEFORE_EDGE',proposals=records,errorType=type(error).__name__,error=str(error)))
  raise
 receipt=save(c['evidenceOut']/f'native-producer-coverage-{index:06d}-complete.json',dict(source,
  status='COMPLETE_READ_ONLY_WITNESSES',proposals=records,coverageComplete=True))
 value['coverageReceipt']=receipt
 return value

def observe(c,p,b,w,issued,*,templates=True,queries=(),full=None):
 c['gc2ReadHistory']=copy.deepcopy(issued)
 # Read-only convergence retries never produce a block or publish a packet.
 for attempt in range(5):
  try:
   native=pool_state(c,w);pool=native['pool'];txs=copy.deepcopy(issued)
   for txid,value in pool.items():
    wire={name:value['transaction'][name] for name in w.CORE_KEYS-{'id'}}
    need(txid not in txs or txs[txid]==wire,'previously retained native transaction bytes changed')
    txs[txid]=wire
   want_full=bool(pool) or (c.get('fullObservation',False) if full is None else full)
   result=b.observe(c,p,pool_ids=list(pool),txs=txs,full=want_full,queries=queries)
   if result['protected'] is None:result['protected']=c['runtimeOwner'].protected(c)
   result['fullStateSnapshot']=want_full
   need(result['checkpoint']['block']==native['sink'],'source changed between native observations')
   templates_=[];selected=[];clocks=[]
   producer=c['producerPolicy'].producer_binding(c,result);pay=producer['payAddress']
   for n in range(1,5):
    with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
     source=c['audit'].request(peer,'getBlock',{'hash':c['workerScope']['source']['block'],'includeTransactions':False})['block']
     need(source['verboseData']['isChainBlock'],'native worker scope source left selected ancestry')
     if templates:
      t=c['audit'].request(peer,'getBlockTemplate',{'payAddress':pay,'extraData':[]})
      h=t['block']['header'];need(t['isSynced'] and h['parentsByLevel'][0]==[native['sink']]
       and h['blueScore']==result['checkpoint']['blue']+1 and h['daaScore']==native['virtualDaa'],'native next template context differs')
      body={};order=[];coinbase=0
      for raw in t['block']['transactions']:
       if raw['subnetworkId']==COINBASE:coinbase+=1;continue
       value=copy.deepcopy(raw);value.setdefault('id',(value.get('verboseData') or {}).get('transactionId','00'*64))
       value['id']=w.transaction_id(value);tx=w.core(value);txid=tx['id']
       need(txid in pool and w.encode(tx)==w.encode(pool[txid]['transaction']) and txid not in body,
            'native template includes unknown/repeated/changed transaction')
       body[txid]={name:tx[name] for name in w.CORE_KEYS-{'id'}};order.append(txid)
      need(coinbase==1,'one native coinbase required')
      templates_.append(t);selected.append({'body':body,'order':order});clocks.append({'blue':h['blueScore'],'daa':h['daaScore']})
     need(c['audit'].request(peer,'getBlockDagInfo')['sink']==native['sink'],'source drift during native template review')
   need(pool_state(c,w)==native,'native mempool changed during edge review')
   result.update(poolFees={txid:v['fee'] for txid,v in pool.items()},nativeProducer=producer,
     bodySelectionPolicy=c['producerPolicy'].POLICY,
     nativeProposals=[dict(node=n,**value) for n,value in enumerate(selected,1)],
     selectedTransactions=selected[0]['body'] if templates else None,
     selectedTransactionOrder=selected[0]['order'] if templates else None,templateClocks=clocks)
   if templates:
    for row,t in zip(result['nodes'],templates_,strict=True):row['template']=t
    result['nativeProducerAdmission']=collect_producer_admission(c,p,result,w,native)
    selected_index=result['nativeProducerAdmission']['selection']['proposalIndex']
    last=result['nativeProducerAdmission']['proposals'][selected_index]
    result['selectedTransactions']=last['transactions'];result['selectedTransactionOrder']=last['transactionOrder']
   return result
  except RuntimeError as error:
   if attempt==4 or not any(s in str(error) for s in ('mempool','mempools','missing, unexpected')):raise
   time.sleep(.2)
 raise AssertionError('unreachable observation retry')

def selected_block(c,head,block):
 results=native_four(c,head,'getBlock',{'hash':block,'includeTransactions':True});value=results[0]['block']
 need(value['header']['hash']==block and value['verboseData']['isChainBlock'] and not value['verboseData']['isHeaderOnly']
      and value['header']['blueScore']<=head['blue'],'native source is not a selected ancestor')
 return results,value

def event_eligibility(c,observed,tx,entry,group,packet,b,w,k):
 head=observed['checkpoint'];scope=c['workerScope'];stage=packet['stage'];ordinal=packet['purpose']
 if stage=='ready':
  raise RuntimeError('Ready publication predates this held Gen5 recovery scope')
 if stage=='joint-ready':
  rounds=scope['calendar']['rounds'];blue=head['blue'];daa=observed['nodes'][0]['virtualDaa']
  need(blue>=max(rounds[0]['blue'][4],rounds[1]['blue'][4]) and blue+1<rounds[0]['blue'][5]
       and daa<rounds[0]['releaseFromDaa'],'joint-ready is outside native unsigned current window')
  checks=[]
  for name,key in [('tb1-successor-joint-ready',head['block']),('tb1-successor-ready','EXEC/selected'),('tb1-successor-ready','PANEL/selected')]:
   raw=native_four(c,head,'getPalwFenceSchedule',{'view':name,'key':key});v=raw[0]
   need(v['available'],'native readiness review unavailable')
   detail=json.loads(v['viewJson'])
   if name=='tb1-successor-joint-ready':need(not v['found'] and detail['point']==head['block'] and detail['jointReady'] is None,'joint-ready already exists')
   else:
    purpose=0 if key.startswith('EXEC') else 1
    need(v['found'] and detail['selectedTip']==head['block'] and detail['roundRef']==rounds[purpose]['round']
         and detail['dealerQuorumMet'] is True and len(detail['qualifiedDealers'])>=3,'selected native ready quorum differs')
   checks.append({'view':name,'key':key,'fourPeers':raw})
  return {'kind':'native-joint-ready-eligibility','checks':checks}
 need(ordinal in (0,1) and stage in ('freeze','batch','reference'),'unknown native event publication')
 sources=[]
 if stage=='batch':
  name='freeze-certificate-'+packet['round']+'.packet'
  prior=next(v for v in group['entries'] if v['packet']==name)
  action=w.action_id(head['genesis'],prior['assignment'],name)
  raw,item=w.public_file(Path(group['journal'])/('funded-action-'+action+'.signed'),w.MAX_BYTES)
  signed=w.signed_record(raw);freeze=k.inspect(signed,prior,scope,observed['templateClocks'][0])
  need(freeze['stage']=='freeze' and all(row['freeze']==freeze['freeze'] for row in packet['rows']),'retained freeze differs from release shares')
  close=freeze['close'];signed_packets=packet['signedPackets'];expected_payload=tx['payload'];sources.append(item);batch=None
 elif stage=='freeze':
  close=packet['close'];signed_packets=packet['signedPackets'];expected_payload=tx['payload'];batch=None
 else:
  close=packet['close'];batch=packet['batch'];block_rows,block=selected_block(c,head,batch);sources.append({'nativeSelectedBatch':block_rows})
  batches=[t for t in block['transactions'] if t['subnetworkId']==w.LIFECYCLE and t['payload'].startswith(b'TB1REL03'.hex())]
  need(len(batches)==1,'certificate source lacks one exact native release batch')
  decoded=k.release_rows(w.hexbytes(batches[0]['payload']),packet['round'])
  signed_packets=[v['signedPacketHex'] for v in decoded];expected_payload=batches[0]['payload']
 source_rows,source=selected_block(c,head,close);sources.append({'nativeSelectedClose':source_rows})
 need(source['header']['blueScore']==scope['calendar']['rounds'][ordinal]['blue'][5],'event close belongs to another native round cut')
 key='/'.join([head['block'],('EXEC','PANEL')[ordinal],stage,close,batch or '-',*signed_packets])
 views=native_four(c,head,'getPalwFenceSchedule',{'view':'tb1-event-publication-review-v5','key':key})
 value=views[0];need(value['available'] and value['found'],'native event publication review unavailable')
 decoded=json.loads(value['viewJson'])
 need(decoded['version']==5 and decoded['point']==head['block'] and decoded['close']==close
      and decoded['payload']==expected_payload,'native reconstruction differs from retained signed payload/source')
 return {'kind':'native-event-publication-review-v5','stage':stage,'point':head['block'],'close':close,'batch':batch,
         'fourPeers':views,'sourceRecords':sources,'referenceChecksAuthenticatedBatchRatherThanReferencePayload':stage=='reference'}

def public_rows(c,head):
 cache=c.get('futureRowsCache')
 if cache is not None and cache['checkpoint']==head:return cache
 proofs=native_four(c,head,'getPalwStateProof',{'blockHash':head['block'],'collection':'kernel-aux-v32'})
 rows=c['futureScopeModule'].authenticated_rows(proofs,dict(head,parentStateRoot=head['palwCommitment']),c['futureReader'])
 committed={'point':head['parent'],'root':head['palwCommitment'],'committedBy':head['block']}
 directory=c.get('evidenceOut')
 need(isinstance(directory,Path) and directory.is_dir(),'a new evidence output is required for current native source proofs')
 proof_ref=save(directory/('parent-state-proof-'+head['block']+'.json'),proofs[0])
 digest=hashlib.sha256(json.dumps(proofs[0],sort_keys=True,separators=(',',':')).encode()).hexdigest()
 record=save(directory/('parent-state-proof-'+head['block']+'-four-peers.json'),{
  'schema':'same-claim-native-worker-parent-state-proof-v1','checkpoint':head,'committedState':committed,
  'fourPeers':[{'node':n,'rawProof':proof_ref,'canonicalJsonSha256':digest} for n in range(1,5)],
  'allFourRawRepliesEqual':True,'eachReplyVerifiedIndependently':True,
  'reader':{'path':str(c['futureScopeModule'].READER),'sha256':c['futureScopeModule'].READER_SHA},
  'doesNotClaimTipPoststate':True})
 value={'rows':rows,'fourProofs':proofs,'checkpoint':copy.deepcopy(head),'committedState':committed,'proofReference':record}
 c['futureRowsCache']=value
 c.setdefault('nativeSourceProofs',[]).append(record)
 return value

def native_eligibility(c,observed,tx,entry,group,packet,b,w,k):
 callbacks={'native_four':native_four,'selected_block':selected_block,'public_rows':public_rows,
  'event_eligibility':lambda ctx,obs,t,e,g,decoded:event_eligibility(ctx,obs,t,e,g,decoded,b,w,k)}
 return c['futureEligibility'].verify(c,observed,tx,entry,group,packet,w,callbacks)

def native_stages(authorizations,ids):
 return [(txid,authorizations[txid]['packet']) for txid in ids
         if authorizations[txid]['kind']=='native-worker']

def cho_progress(authorizations,included,edge_count):
 values=[(txid,packet,included[txid]) for txid,packet in native_stages(authorizations,included)
         if packet['stage']=='epoch-start']
 need(len(values)<=1,'one old-cohort CHO carrier at most')
 if not values:return None
 txid,packet,index=values[0]
 need(0<=index<edge_count,'CHO inclusion index differs from actual selected edges')
 return {'txid':txid,'packet':packet,'inclusionIndex':index,'childrenAfter':edge_count-index-1}

def calendar_matches_successor(calendar,old,certified):
 if not (calendar['epoch']==certified['epoch'] and calendar['assignment']==certified['assignment']
         and calendar['authority']==certified['authority'] and calendar['sourceRound']==old['rounds'][2]['round']):
  return False
 return all(calendar['rounds'][i]['blue']==row['blue']
  and calendar['rounds'][i]['releaseFromDaa']==row['releaseFromDaa']
  and calendar['rounds'][i]['deadlineExclusiveDaa']==row['deadlineExclusiveDaa']
  for i,row in enumerate(certified['opening']['rounds']))

def calendar_progress(c,source,k):
 actual=c['futureReader'].decode_calendar(source['rows']);old=c['workerScope']['calendar']
 immutable={'epoch','block','parent','sourceRound','assignment','authority','rounds','seats',
            'serviceUntilExclusive','evidenceUntilExclusive','exposureSompi'}
 need(set(actual)-{'selectedSuccessor'}==set(old)-{'selectedSuccessor'}==immutable,
      'native cohort calendar has unknown or missing immutable fields')
 need({name:actual[name] for name in immutable}=={name:old[name] for name in immutable},
      'immutable native cohort calendar changed before authenticated CHO')
 selected=actual.get('selectedSuccessor');prior=c.get('selectedSuccessorConfirmed')
 if prior is not None:need(selected==prior,'an already-selected native successor changed or disappeared')
 report={'immutableFieldsEqual':True,'selectedSuccessor':selected,'sourceRows':[]}
 if selected is not None:
  frozen=k.frozen_from_rows(source['rows'],old)
  need(frozen['terms']==c['workerScope']['nativeContract']['roleTerms']
       and frozen['round']==old['rounds'][2]['round'],'successor freeze changes signed ROLE policy/round')
  role=k.selected_from_rows(source['rows'],old,frozen);raw=bytes.fromhex(role['seatsHex'])
  need(len(raw)==528,'native four-seat ROLE assignment extent differs')
  seats=[]
  for seat in range(4):
   row=raw[132*seat:132*(seat+1)]
   seats.append({'seat':seat,'operator':row[:64].hex(),
     'bond':{'transactionId':row[64:128].hex(),'index':int.from_bytes(row[128:132],'little')}})
  mapped={'block':role['block'],'parent':role['parent'],'round':frozen['round'],
          'assignment':frozen['freeze'],'seats':seats}
  need(selected==mapped,'added selected successor differs from authenticated native freeze/CRA rows')
  need(len({v['operator'] for v in seats})==len({token(v['bond']) for v in seats})==4,
       'native successor repeats operator or collateral identities')
  candidates={(v['operator'],v['transactionId'],v['index']) for v in frozen['candidates']}
  need(all((v['operator'],v['bond']['transactionId'],v['bond']['index']) in candidates for v in seats),
       'native successor contains a seat outside the exact frozen candidate vector')
  c['selectedSuccessorConfirmed']=copy.deepcopy(selected)
  report.update(addedSinceScope='selectedSuccessor' not in old,
    sourceRows=[frozen['sourceRow'],role['sourceRow']],parentStateProof=source['proofReference'])
 return report

def future_boundary(c,p,b,w,k,observed,authorizations,included,edges):
 head=observed['checkpoint'];cal=c['workerScope']['calendar'];scope=c['workerScope']
 bounds=b.bound(p,head,observed['templateClocks']);candidate=observed['templateClocks'][0]
 selected=native_stages(authorizations,observed['nodes'][0]['pool'])
 report={'schema':'same-claim-native-worker-per-edge-boundary-v1','checkpoint':head,
  'candidateClock':candidate,'assignment':cal['assignment'],'bounds':bounds,'futureGuarantee':False,
  'noDaaToBlueConversion':True,'successorWorkerDutiesAuthorized':False}
 cho=cho_progress(authorizations,included,len(edges))
 if cho is not None:
  certified=c.get('certifiedForCho');need(certified is not None,'CHO lacks retained pre-inclusion certified opening')
  need(cho['childrenAfter']<2,'certified CHO already has its two proof children; old scope must stop')
  need(not observed['nodes'][0]['pool'],'post-CHO proof children require the entire native pool to be empty')
  need(candidate['blue']<certified['firstVssStartBlue'] and candidate['daa']<certified['firstReleaseFromDaa'],
       'post-CHO proof child reaches actual successor VSS/release')
  report.update(mode='post-CHO-proof',cho=cho,certifiedSuccessor=certified)
  return report
 role_close=cal['rounds'][2]['blue'][5]
 role_selected=[(txid,v) for txid,v in selected if v['stage']=='role-close']
 if candidate['blue']==role_close:
  need(len(role_selected)==1,'exact ROLE-close edge requires its authenticated native role-freeze carrier')
  report['requiredTransactionId']=role_selected[0][0]
 elif role_selected:raise RuntimeError('ROLE freeze selected away from its exact signed close')
 current=None
 def source_now():
  nonlocal current
  if current is None:
   current=public_rows(c,head)
   report['calendarProgress']=calendar_progress(c,current,k)
   need(k.source_contract(current['rows'],cal)==scope['nativeContract'],'current signed contract changed')
  return current
 if selected or head['block']==scope['source']['block']:source_now()
 if head['blue']>=role_close and c.get('roleFreezeConfirmed') is None:
  prior=[(txid,included[txid]) for txid,v in native_stages(authorizations,included) if v['stage']=='role-close']
  need(len(prior)<=1,'repeated ROLE freeze inclusion')
  elapsed=None if not prior else len(edges)-prior[0][1]-1
  if elapsed is not None and elapsed<2:
   report['roleFreezeProofPendingActualChildren']=2-elapsed
  else:
   src=source_now();frozen=k.frozen_from_rows(src['rows'],cal)
   need(frozen['terms']==scope['nativeContract']['roleTerms'],'ROLE freeze changed its original signed terms')
   replies,block=selected_block(c,head,frozen['block'])
   need(block['header']['blueScore']==role_close,'committed ROLE freeze names another close')
   c['roleFreezeConfirmed']={'freeze':frozen,'parentStateProof':src['proofReference'],'selectedCloseReplies':replies}
 report['roleFreezeConfirmed']=c.get('roleFreezeConfirmed')
 old_end=max(r['deadlineExclusiveDaa'] for r in cal['rounds'])
 epoch_selected=[(txid,v) for txid,v in selected if v['stage']=='epoch-start']
 need(len(epoch_selected)<=1,'multiple CHO carriers selected')
 certified=None
 if current is not None or candidate['daa']>=old_end or epoch_selected:
  src=source_now()
  certified=c['futureScopeModule'].certified_successor_opening(src['rows'],head,cal,scope['nativeContract'],
    scope['stageReservation'],k,c['futureEligibility'])
  report['parentStateProof']=src['proofReference']
 if candidate['daa']>=old_end:
  need(certified is not None,'old duty end cannot be crossed without the actual accepted HCR opening')
 if certified is not None:
  need(candidate['blue']<certified['firstVssStartBlue'] and candidate['daa']<certified['firstReleaseFromDaa'],
       'next child reaches the actual certified successor VSS/release')
  report['certifiedSuccessor']=certified
 if epoch_selected:
  need(certified is not None and epoch_selected[0][1]['opening']==certified['opening'],
       'selected CHO differs from the current accepted HCR opening')
  need(candidate['blue']+2<certified['firstVssStartBlue'],
       'selected CHO leaves no two strictly pre-VSS proof children')
  c['certifiedForCho']=certified
 report['mode']='current-cohort-native-duty'
 return report

def successor_completion(c,p,b,w,k,final,authorizations,included,edges):
 cho=cho_progress(authorizations,included,len(edges))
 if cho is None:return None
 need(cho['childrenAfter']==2,'CHO scope ends only after exactly two actual proof children')
 certified=c.get('certifiedForCho');need(certified is not None,'missing exact pre-CHO certificate evidence')
 head=final['checkpoint'];source=public_rows(c,head)
 actual=c['futureReader'].decode_calendar(source['rows']);old=c['workerScope']['calendar']
 need(calendar_matches_successor(actual,old,certified),'native committed successor handover differs from the accepted HCR/CHO')
 contract=k.source_contract(source['rows'],actual)
 need(contract['opening']==certified['opening'],'committed successor opening differs from the exact certificate')
 need(head['blue']<certified['firstVssStartBlue'] and head['daa']<certified['firstReleaseFromDaa'],
      'held successor proof reaches its actual first VSS/release')
 selected_replies,_=selected_block(c,head,actual['block'])
 return {'schema':'same-claim-certified-successor-proof-v1','cho':cho,'certifiedSuccessor':certified,
  'actualCalendar':actual,'actualContract':contract,'parentStateProof':source['proofReference'],
  'selectedHandoverReplies':selected_replies,'exactlyTwoPostChoChildren':True,
  'nextCohortWorkersRequireNewScopeAndInstalledRoutes':True}

def final_native_effects(c,p,b,w,k,final,authorizations,included,edges,complete):
 required=[(txid,packet) for txid,packet in native_stages(authorizations,included)
           if complete.get(txid) and packet['stage'] in ('role-close','role-reference','handover')]
 gc2_effects=gc2_native_effects(c,final,w,authorizations,included,edges,complete)
 if not required:return gc2_effects
 source=public_rows(c,final['checkpoint']);rows=source['rows'];scope=c['workerScope'];cal=scope['calendar']
 frozen=k.frozen_from_rows(rows,cal)
 need(frozen['terms']==scope['nativeContract']['roleTerms'],'accepted ROLE effect changes original signed terms')
 replies,block=selected_block(c,final['checkpoint'],frozen['block'])
 need(block['header']['blueScore']==cal['rounds'][2]['blue'][5],'accepted ROLE freeze is not the exact signed close')
 effects=[]
 for txid,packet in required:
  value={'txid':txid,'stage':packet['stage'],'parentStateProof':source['proofReference'],
         'roleFreeze':frozen,'nativeSelectedClose':replies,'nativeAcceptanceProvedSeparately':True}
  if packet['stage']=='role-reference':
   value['selectedRole']=k.selected_from_rows(rows,cal,frozen)
  if packet['stage']=='handover':
   certified=c['futureScopeModule'].certified_successor_opening(rows,final['checkpoint'],cal,scope['nativeContract'],
       scope['stageReservation'],k,c['futureEligibility'])
   need(certified is not None and certified['opening']==packet['opening'],
        'accepted HCR effect is absent or has another certified opening')
   authority=authorizations[txid]['currentTurnNativeEligibility']['successorAuthority']
   need(certified['authority']==authority,'accepted HCR authority differs from actual native preview')
   value['certifiedSuccessor']=certified
  effects.append(value)
 return effects+gc2_effects

def target_state(p,head,edge_count,authorizations,included):
 cho=cho_progress(authorizations,included,edge_count)
 if cho is not None and cho['childrenAfter']==2:return 'certified_successor_proof_tail'
 need(cho is None or cho['childrenAfter']<2,'more than two post-CHO children are forbidden')
 ordinary={v['txid'] for v in p['transactions']}<=set(included)
 tail=all(i+2<edge_count for i in included.values())
 if edge_count<p['minimumChildren'] or not ordinary or not tail:return None
 if p['stopAtDaa'] is not None and head['daa']<p['stopAtDaa']:return None
 return 'proof_tail_reached' if p['mode']=='transactions' else 'bounded_empty_target_reached'

def authorize(c,p,b,w,k,observed,primary,all_authorized,included):
 txs=observed['nodes'][0]['transactions'];pool=observed['nodes'][0]['pool'];selected=observed['selectedTransactions'];proofs={}
 reads={v['outpoint']:v for v in observed['nodes'][0]['backing']['outpoints']} if observed['nodes'][0]['backing'] else {}
 for txid,t in pool.items():
  tx=dict(t,id=txid);w.encode(tx)
  if txid in primary:
   before=copy.deepcopy(observed);plan=copy.deepcopy(p);plan['transactions']=[primary[txid]]
   b.validate_funding(plan,before);need(observed['poolFees'][txid]==primary[txid]['feeSompi'],'native ordinary fee differs')
   groups=[group for group in c.get('nativePaidGroupDescriptors',[]) if txid in group['ids']]
   need(len(groups)<=1,'primary appears in multiple native paid groups')
   if primary[txid]['kind']=='successor-key06':
    need(not groups,'KEY06 cannot be relabeled as a native paid group')
    native=module(c['producerPolicy'].KEY06,c['producerPolicy'].KEY06_SHA,'native_key06_current_authority')
    proof=native.verify(c,observed,tx,primary[txid],w,{'native_four':native_four,'public_rows':public_rows})
    proofs[txid]={'kind':'reviewed-key06-primary','intent':primary[txid],'nativeKey06Authority':proof}
   elif groups:
    witness=c['producerPolicy'].group_evidence(observed,groups[0],w)
    proofs[txid]={'kind':'reviewed-paid-primary','intent':primary[txid],'group':groups[0],'nativeProducerAdmission':witness}
   else:
    need(tx['subnetworkId']=='00'*20 and tx['payload']=='','non-ordinary primary requires its typed native authority')
    proofs[txid]={'kind':'reviewed-ordinary','intent':primary[txid]}
   continue
  route=gc2_route(tx,c['workerScope'],c['gc2Module'])
  if route is not None:
   proofs[txid]=gc2_authorize(c,observed,tx,route,w)
   continue
  need(len(tx['inputs'])==1,'unknown multi-input native worker carrier')
  point=token(tx['inputs'][0]['previousOutpoint']);need(point in c['workerEntries'],'transaction spends an unapproved worker fee point')
  entry,group=c['workerEntries'][point];need(entry['sourceCoin'] is not None,'native worker fee was not unspent at scope source')
  r=reads[point];need(r['present'],'native worker fee input is absent at actual parent')
  coin=b.public_coin(r,observed['nodes'][0]['publicUtxos'])
  need(coin==entry['sourceCoin'],'native worker source UTXO changed from reviewed scope')
  journal=w.verify_journal(tx,observed['checkpoint'],entry,coin,group['payerScriptPublicKey'],group['journal'])
  need(journal['feeSompi']==observed['poolFees'][txid],'four native mempool fees differ from exact worker envelope')
  packet=k.inspect(tx,entry,c['workerScope'],observed['templateClocks'][0])
  native=native_eligibility(c,observed,tx,entry,group,packet,b,w,k)
  proofs[txid]={'kind':'native-worker','node':entry['node'],'journal':journal,'packet':packet,
                'currentTurnNativeEligibility':native,'absentFromLatestProducerProposal':txid not in selected}
 need(not set(pool)&set(included),'previously included transaction returned to the native pool')
 for txid in selected:
  need(txid in proofs,'native producer proposal lacks authorized inclusion')
 for txid,value in proofs.items():
  if txid in all_authorized:
   old=all_authorized[txid]
   need(old['kind']==value['kind'] and (old['kind'] not in ('native-worker','native-gc2-worker') or old['journal']==value['journal']),
        'native carrier authority changed across deferred edges')
  all_authorized[txid]=value
 workers=[v for v in all_authorized.values() if v['kind']=='native-worker']
 need(len(workers)<=61 and len({(v['node'],v['packet']['packet']) for v in workers})==len(workers),
      'one exact carrier per named native duty, maximum61')
 need(sum(v['journal']['feeSompi'] for v in workers)<=42700000,'named native worker fee budget exceeded')
 gc2_authority_budget(all_authorized,c['workerScope'])
 c.update(gc2ReadAuthorities=all_authorized,gc2ReadPrimary=primary)
 return proofs

def advance_edge(c,p,b,w,before,index,out,env,issued):
 directory=out/f'edge-{index:04d}';directory.mkdir(mode=0o700)
 bounds=b.bound(p,before['checkpoint'],before['templateClocks'])
 allowed,required=c['producerPolicy'].allowed_body(before,b,w,c['actualIncluded'])
 save(directory/'before.json',before);c['m'].save_bytes(directory/'clock-before.json',(V/'clock.json').read_bytes())
 save(directory/'nonce-before.json',c['common'].inventory(V/'nonce'))
 controller=c['runtimeOwner'].paced_controller(c);checked(controller['controller'])
 controller=module(RETRY,RETRY_SHA,'worker_clock_read_retry').controller(controller);checked(controller['controller'])
 command=[sys.executable,'-B',controller['controller']['path'],*controller['arguments'],'--blocks','1','--before-blue',str(bounds['beforeBlue'])]
 if required is not None:command+=['--require-transaction',required]
 save(directory/'intent.json',{'command':command,'parent':before['checkpoint'],'nativeNext':before['templateClocks'],
     'reviewedProposalIds':before['selectedTransactionOrder'],'allowedTransactions':allowed,
     'requiredTransactionId':required,'bodySelectionPolicy':c['producerPolicy'].POLICY,
     'nativeProducer':before['nativeProducer'],'bounds':bounds,'clockWriter':controller['controller'],
     'wrappedClockWriter':controller['wrappedClockWriter'],'readRetryPolicy':controller['readRetryPolicy']})
 child=None;permit=None;code=None
 try:
  with (directory/'pacer.log').open('xb') as log:
   child=subprocess.Popen(command,cwd=b.REPO,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
  code=child.wait(timeout=320)
 finally:
  try:c['m'].stop_owned(child,'owned native-worker one-edge pacer')
  finally:
   permit=c['m'].park_permit(directory,'paced')
   save(directory/'pacer-result.json',{'pid':None if child is None else child.pid,'returncode':code,'permit':permit})
 need(code==0,'normal one-edge pacer failed; held, no automatic retry')
 wanted={'sink':before['checkpoint']['block'],'daa':before['nodes'][0]['virtualDaa']}
 if required is not None:wanted['transactionId']=required
 need(permit is not None and permit['value']==wanted,'native one-edge permit changed')
 after=observe(c,p,b,w,issued,templates=False)
 save(directory/'after.json',after)
 need(after['checkpoint']['parent']==before['checkpoint']['block'] and after['checkpoint']['blue']==before['checkpoint']['blue']+1
      and after['checkpoint']['daa']==before['templateClocks'][0]['daa'],'native child differs from reviewed direct edge')
 actual,actual_order=c['producerPolicy'].actual_body(after,allowed,required,w,c['actualIncluded'],before.get('paidGroupReviews',[]))
 need(not before.get('paidGroupReviews') or callable(c.get('paidGroupActualMarkers')),'paid body lacks its typed marker verifier')
 paid_markers=c['paidGroupActualMarkers'](after,before,actual) if 'paidGroupActualMarkers' in c else []
 need(after['clock']['timestampMs']>=before['clock']['timestampMs'],'normal clock moved backwards')
 c['runtimeOwner'].preserve(before['protected'],after['protected'])
 c['m'].save_bytes(directory/'clock-after.json',(V/'clock.json').read_bytes())
 save(directory/'nonce-after.json',c['common'].inventory(V/'nonce'))
 receipt=save(directory/'result.json',{'status':'PASS','before':ref(directory/'before.json'),'after':ref(directory/'after.json'),
  'permit':permit,'actualTransactionIds':actual_order,'actualTransactions':actual,'pacerLog':ref(directory/'pacer.log'),
  'reviewedProposalIds':before['selectedTransactionOrder'],'requiredTransactionId':required,
  'proposalMatchedActualBody':actual==before['selectedTransactions'] and actual_order==before['selectedTransactionOrder'],
  'bodySelectionPolicy':c['producerPolicy'].POLICY,'receiptProducer':ref(Path(__file__).resolve()),
  'actualPaidMarkers':paid_markers,
  'helperClockWrites':0,'headerOrDaaOverrides':0,'nativeOrdinaryPermitOnly':True})
 return receipt,after

def acceptance_proof(c,p,b,first,final,edges,issued,included,authorizations,out):
 chain=[load(checked(load(checked(edge))['after']))['checkpoint']['block'] for edge in edges]
 reports=[];complete={}
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   dag=c['audit'].request(peer,'getBlockDagInfo');need(dag['sink']==final['checkpoint']['block'],'acceptance source drift')
   history=c['audit'].request(peer,'getVirtualChainFromBlock',{'startHash':p['parent']['block'],'includeAcceptedTransactionIds':True})
   need(not history['removedChainBlockHashes'] and history['addedChainBlockHashes']==chain,'native selected history differs from paced edges')
   native={}
   for txid,index in included.items():
    accepting=[g['acceptingBlockHash'] for g in history['acceptedTransactionIds'] if txid in g['acceptedTransactionIds']]
    expected=[chain[index+1]] if index+1<len(chain) else []
    need(accepting==expected,'carrier native acceptance was missing, repeated or in another child')
    native[txid]={'inclusionBlock':chain[index],'acceptingBlock':expected[0] if expected else None,
                 'proofChild':chain[index+2] if index+2<len(chain) else None}
    complete[txid]=index+2<len(chain)
   need(c['audit'].request(peer,'getBlockDagInfo')==dag,'head drift during native acceptance proof')
   reports.append({'node':n,'history':history,'transactions':native})
 need(all(r['history']==reports[0]['history'] for r in reports),'four selected acceptance journals differ')
 reads={v['outpoint']:v for v in final['nodes'][0]['backing']['outpoints']} if final['nodes'][0]['backing'] else {}
 public=[];spent_gc2_changes=[]
 for txid,done in complete.items():
  if not done:continue
  t=issued[txid]
  for i in t['inputs']:need(not reads[token(i['previousOutpoint'])]['present'],'accepted carrier input remains unspent')
  for index,o in enumerate(t['outputs']):
   r=reads[txid+':'+str(index)]
   if not r['present']:
    spent_gc2_changes.append(gc2_spent_change(txid,index,issued,included,authorizations,complete));continue
   need(r['present'] and not r['isCoinbase'] and r['amount']==o['value']
        and f"{r['scriptVersion']:04x}"+r['scriptHex']==o['scriptPublicKey'],'accepted carrier output differs')
   public.append(b.public_coin(r,final['nodes'][0]['publicUtxos']))
 value={'schema':'same-claim-native-worker-acceptance-proof-v1','status':'PASS','fourNodeAcceptance':reports,
        'included':included,'completeProofTailByTransaction':complete,'publicOutputs':public,
        'gc2ChangesConsumedByAcceptedPayments':spent_gc2_changes,
        'ordinaryIntentIds':[v['txid'] for v in p['transactions']],
        'authorizations':authorizations,'selectedCheckpoint':final['checkpoint'],
        'domainSettlementSuccessInferred':False}
 return save(out/'transaction-proof.json',value),complete

def main():
 parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('mode',choices=('self-test','review','execute'))
 parser.add_argument('--plan',type=Path);parser.add_argument('--plan-sha256');parser.add_argument('--review',type=Path)
 parser.add_argument('--review-sha256');parser.add_argument('--out',type=Path);a=parser.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin' and sys.version_info>=(3,11),'authorized Mac Python3.11+ required')
 b,w,k=boot();b.pure_tests();w.pure_tests();k.pure_tests()
 if a.mode=='self-test':print(json.dumps({'guardTests':'PASS','runtimeOperations':0}));return
 need(a.plan and a.plan_sha256 and a.out,'exact plan and new output required')
 plan_ref={'path':str(a.plan),'sha256':a.plan_sha256};p=validate_plan(load(checked(plan_ref)),b)
 c=b.context(normal_plan(p,b),b.module());p=scope_context(c,p,b,w,k)
 b.newdir(a.out);c['evidenceOut']=a.out
 static=c['m'].static_inputs();permit_rule=b.native_permit_rule(c);c['nativePermitRule']=permit_rule
 primary={v['txid']:v for v in p['transactions']};issued={};authorizations={};included={};edges=[];miner=None
 c['actualIncluded']=included
 with ExitStack() as stack:
  for path in (b.REPO/'target/.palw-native-validation.lock',b.LIVE/'r13-operations/fleet.lock'):
   f=stack.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(b.FLOOR);c['driver'].scan_operators(c['recovery'])
  first=observe(c,p,b,w,issued,queries=p['queriesBefore'],full=True)
  c['runtimeOwner'].preserve(c['protectedTrees'],first['protected'])
  need({key:first['checkpoint'][key] for key in ('block','blue','daa')}==p['parent'],'actual initial parent differs')
  b.body_matches(first,{})
  need(set(primary)<=set(first['nodes'][0]['pool']),'explicit submitted ordinary transaction missing from all4 mempools')
  for txid,intent in primary.items():
   b.validate_funding(dict(p,transactions=[intent]),first)
  first['edgeAuthorizations']=authorize(c,p,b,w,k,first,primary,authorizations,included)
  first['boundaryReview']=future_boundary(c,p,b,w,k,first,authorizations,included,edges)
  if a.mode=='review':
   r=save(a.out/'review.json',{'schema':'same-claim-native-worker-future-advance-review-v1',
    'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'workerScope':p['workerScope'],'candidate':c['candidate'],
    'before':save(a.out/'before.json',first),'nativePermitRule':permit_rule,'staticInputs':static,
    'runtimeContext':p['runtimeContext'],'runtimeOperations':0,'newWorkerEligibility':'Every allowed native worker has genuine same-parent Node1 proposal membership and current semantic authority',
    'minimumChildren':p['minimumChildren'],'maximumChildren':p['children'],'stopAtSuccessor':True,
    'nativeSourceProofs':c.get('nativeSourceProofs',[])})
   print(json.dumps({'review':r,'runtimeOperations':0}),flush=True);return
  need(a.review and a.review_sha256,'exact prior review required');review_ref={'path':str(a.review),'sha256':a.review_sha256}
  review=load(checked(review_ref))
  need(review['schema']=='same-claim-native-worker-future-advance-review-v1' and review['helper']==ref(Path(__file__).resolve())
       and review['plan']==plan_ref and review['workerScope']==p['workerScope'] and review['candidate']==c['candidate']
       and review['nativePermitRule']==permit_rule and review['staticInputs']==static,'mixed review binding differs')
  prior=load(checked(review['before']))
  need(prior['checkpoint']==first['checkpoint'] and prior['clock']==first['clock']
       and prior['processes']==first['processes'],'source/process/clock changed since review')
  c['runtimeOwner'].preserve(prior['protected'],first['protected'])
  for txid in primary:
   need(prior['nodes'][0]['pool'][txid]==first['nodes'][0]['pool'][txid],'reviewed ordinary signed bytes changed')
  save(a.out/'before.json',first)
  save(a.out/'intent.json',{'review':review_ref,'plan':plan_ref,'workerScope':p['workerScope'],
       'minimumChildren':p['minimumChildren'],'maximumChildren':p['children'],'helperSignatures':0,'helperSubmissions':0})
  phase='prepared';after=first;reason='maximum_children_held';start=time.monotonic();failure=None;proof=None;complete={}
  try:
   c['common'].install_interrupt_cleanup();env=c['runtimeOwner'].runtime_env(c)
   command=[sys.executable,'-Bu',str(V/'metal_devnet.py')]
   save(a.out/'miner-intent.json',{'command':command,'environment':env,'cwd':str(b.REPO),'staticInputs':static,'nativePermitRule':permit_rule})
   with (a.out/'miner.log').open('xb') as log:
    miner=subprocess.Popen(command,cwd=b.REPO,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
   save(a.out/'miner-started.json',{'pid':miner.pid,'command':command})
   for index in range(1,p['children']+1):
    phase='reviewing-native-edge-'+str(index);need(miner.poll() is None,'owned native miner exited')
    if time.monotonic()-start>=p['maxWallSeconds']:reason='wall_budget_held';break
    before=first if index==1 else observe(c,p,b,w,issued)
    for item in [p['workerScope'],*c['workerScope']['dependencies']]:checked(item)
    for group in c['workerScope']['fees']+c['workerScope']['gc2Groups']:checked(group['plan'])
    checked({'path':str(GC2),'sha256':GC2_SHA})
    c['runtimeOwner'].preserve(after['protected'],before['protected'])
    b.bound(p,before['checkpoint'],before['templateClocks'])
    before['edgeAuthorizations']=authorize(c,p,b,w,k,before,primary,authorizations,included)
    before['boundaryReview']=future_boundary(c,p,b,w,k,before,authorizations,included,edges)
    for txid,t in before['nodes'][0]['pool'].items():issued[txid]=t
    c['driver'].disk_guard(b.FLOOR);phase='pacing-native-edge-'+str(index)
    receipt,after=advance_edge(c,p,b,w,before,index,a.out,env,issued);edges.append(receipt)
    actual_ids=load(checked(receipt))['actualTransactionIds']
    for txid in actual_ids:included[txid]=len(edges)-1
    save(a.out/f'inclusion-{index:04d}.json',{'edge':receipt,'included':included})
    print(json.dumps({'edge':index,'receipt':receipt,'checkpoint':after['checkpoint'],'includedTransactionIds':actual_ids}),flush=True)
    reached=target_state(p,after['checkpoint'],len(edges),authorizations,included)
    if reached is not None and after['nodes'][0]['pool']=={}:
     reason=reached;break
    progress=cho_progress(authorizations,included,len(edges))
    if progress is not None and progress['childrenAfter']==2:
     reason='successor_boundary_has_unresolved_pending';break
  except BaseException as error:
   failure={'phase':phase,'errorType':type(error).__name__,'error':str(error)}
   reason='held_for_native_review'
  finally:
   cleanup=[]
   try:cleanup.append({'parkedPermit':c['m'].park_permit(a.out,'final')})
   except BaseException as error:cleanup.append({'permitCleanupError':str(error)})
   try:cleanup.append({'minerExit':c['m'].stop_owned(miner,'owned native-worker miner')})
   except BaseException as error:cleanup.append({'minerStopError':str(error)})
   save(a.out/'miner-result.json',{'pid':None if miner is None else miner.pid,'cleanup':cleanup,
        'log':ref(a.out/'miner.log') if (a.out/'miner.log').exists() else None})
  try:
   c['driver'].scan_operators(c['recovery']);c['m'].absent(V/'heartbeat-permit.json');c['m'].absent(V/'floor-parent')
   final=observe(c,p,b,w,issued,templates=False,full=True)
   c['runtimeOwner'].preserve(after['protected'],final['protected'])
   proof,complete=acceptance_proof(c,p,b,first,final,edges,issued,included,authorizations,a.out)
   native_effects=final_native_effects(c,p,b,w,k,final,authorizations,included,edges,complete)
   progress=cho_progress(authorizations,included,len(edges));successor=None
   if progress is not None and progress['childrenAfter']==2:
    successor=successor_completion(c,p,b,w,k,final,authorizations,included,edges)
   ordinary_done=set(primary)<=set(complete) and all(complete.values())
   requested=(reason in ('proof_tail_reached','bounded_empty_target_reached') and len(edges)>=p['minimumChildren']
      and (p['stopAtDaa'] is None or final['checkpoint']['daa']>=p['stopAtDaa']))
   reached_successor=(reason=='certified_successor_proof_tail' and successor is not None)
   good=(failure is None and (requested or reached_successor) and ordinary_done and final['nodes'][0]['pool']=={})
   closing=observe(c,p,b,w,issued,templates=False,queries=p['queriesAfter'] if good else (),full=True)
   need(closing['checkpoint']==final['checkpoint'] and closing['clock']==final['clock']
        and closing['processes']==final['processes'],'source/process/clock drift during acceptance proof')
   c['runtimeOwner'].preserve(final['protected'],closing['protected'])
   final=closing
   if final['nodes'][0]['pool']:
    good=False;reason='new_native_pending_after_proof'
   additions=c['runtimeOwner'].preserve(first['protected'],final['protected'])
   need(final['checkpoint']==after['checkpoint'],'unexpected selected head after owned miner hold')
   result=save(a.out/'operation.json',{'schema':'same-claim-native-worker-future-advance-operation-v1','status':'PASS' if good else 'HELD_INCOMPLETE',
    'helper':ref(Path(__file__).resolve()),'review':review_ref,'plan':plan_ref,'workerScope':p['workerScope'],
    'candidate':c['candidate'],'runtimeContext':p['runtimeContext'],'before':ref(a.out/'before.json'),'after':save(a.out/'after.json',final),
    'selectedChildren':len(edges),'minimumChildren':p['minimumChildren'],'maximumChildren':p['children'],'edges':edges,
    'includedTransactions':included,'transactionProof':proof,'completedRequestedTarget':good,'proofTailComplete':good,
    'stopReason':reason,'failure':failure,'successorProof':successor,'choProgress':progress,
    'requestedNumericalTargetReached':requested,'stoppedAtCertifiedSuccessor':reached_successor,
    'nativeSourceProofs':c.get('nativeSourceProofs',[]),'nativeDutyEffects':native_effects,'pendingNeedsSeparateReview':sorted(final['nodes'][0]['pool']),
    'newJournalRecords':additions,'permitAbsent':True,'floorParentAbsent':True,'nativePermitRule':permit_rule,
    'helperClockWrites':0,'headerOrDaaOverrides':0,'helperSignatures':0,'helperTransactionSubmissions':0,
    'profileChanges':0,'automaticRetry':False,'automaticRollback':False,'resignOnIncomplete':False,'actualSettlement':'NOT_INFERRED'})
   print(json.dumps({'operation':result,'status':'PASS' if good else 'HELD_INCOMPLETE','checkpoint':final['checkpoint'],
                    'completedRequestedTarget':good,'proofTailComplete':good}),flush=True)
  except BaseException as error:
   save(a.out/'held-incomplete.json',{'status':'HELD_INCOMPLETE','failure':failure,'proofErrorType':type(error).__name__,
       'proofError':str(error),'completedEdges':edges,'includedTransactions':included,'cleanup':cleanup,
       'automaticRetry':False,'resignOnIncomplete':False,'helperSignatures':0,'helperSubmissions':0})
   raise
if __name__=='__main__':main()
