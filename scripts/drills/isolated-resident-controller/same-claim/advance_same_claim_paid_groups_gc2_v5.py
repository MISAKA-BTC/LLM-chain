#!/opt/homebrew/bin/python3
"""Bounded ordinary-template pacing of exact retained native paid groups.
Only native observers publish. A fresh plan may append one actual group to a
retained incomplete operation; no packet is regenerated, rewritten or resubmitted.
Selected inclusion, accepted proof tails and domain settlement are separate.
"""
from __future__ import annotations
import argparse,copy,fcntl,hashlib,importlib.util,json,os,subprocess,sys,time
from contextlib import ExitStack
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
WORKERS=E/'advance_same_claim_workers_gc2_v5.py';WORKERS_SHA='8ddb181734ead6a0f1efd88cf29151482353ab6ddd8fab1a8291eaa4dd8ea36c'
OBSERVER=E/'native_paid_observer_scope_v7.py';OBSERVER_SHA='ffe05f7f51b21c452548905dc51742ee19adb893f2d12c8b417a6b790481028a'
PACKETS=E/'native_paid_stage_packets_v2.py';PACKETS_SHA='7481ca0dc23d56f85f2d81db11b2d3cedc895abf37c19126f56cd3b5e87716a4'
EXTRA={'observerScope','group','previousOperation'}
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(isinstance(v,dict) and set(v)=={'path','sha256'},'exact public reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical reference')
 return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module(path,digest,name):
 checked({'path':str(path),'sha256':digest});s=importlib.util.spec_from_file_location(name,path)
 m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def boot():
 g=module(WORKERS,WORKERS_SHA,'paid_group_workers');b,w,k=g.boot()
 return g,b,w,k,module(OBSERVER,OBSERVER_SHA,'paid_group_observers'),module(PACKETS,PACKETS_SHA,'paid_group_packets')
def worker_plan(p,g,b):
 n=copy.deepcopy(p)
 for key in EXTRA:n.pop(key)
 n['schema']='same-claim-native-worker-future-advance-plan-v1'
 g.validate_plan(n,b);return n
def validate_plan(p,g,b):
 need(set(p)==b.PLAN_KEYS|{'workerScope','minimumChildren','stopAtSuccessor'}|EXTRA
  and p['schema']=='same-claim-native-paid-group-advance-plan-v1','exact bounded paid group plan required')
 worker_plan(p,g,b)
 need(p['stopAtDaa'] is None and 1<=p['minimumChildren']<=p['children']<=16,'paid review permits at most16 new edges')
 if p['group'] is not None:need(p['minimumChildren']>=3,'a new paid group needs three selected children for a complete proof target')
 need(p['group'] is not None or p['previousOperation'] is not None,'actual saved group or exact partial continuation required')
 if p['group'] is None:need(p['transactions']==[] and p['mode']=='empty','continuation-only plan cannot add ordinary intents')
 else:need(p['mode']=='transactions','new paid group needs exact transaction intents')
 return p

def signed_hash(t,w):
 raw=w.u16(t['version'])+w.u64(len(t['inputs']))
 for i in t['inputs']:
  sig=w.hexbytes(i['signatureScript'])
  raw+=w.point(i['previousOutpoint'])+w.u64(len(sig))+sig+w.u8(i['sigOpCount'])+w.u64(i['sequence'])
 raw+=w.u64(len(t['outputs']))
 for o in t['outputs']:
  version,script=w.spk(o['scriptPublicKey']);raw+=w.u64(o['value'])+w.u16(version)+w.u64(len(script))+script
 payload=w.hexbytes(t['payload'])
 raw+=w.u64(t['lockTime'])+w.hexbytes(t['subnetworkId'],20)+w.u64(t['gas'])+w.u64(len(payload))+payload
 if t['mass']:raw+=w.u64(t['mass'])
 return hashlib.blake2b(raw,digest_size=64,key=b'TransactionHash64').hexdigest()

def group_binding(spec,scope_ref,w,q):
 need(set(spec)=={'stage','observerReceipt','job','kind','claim'},'exact native group authority required')
 stage=checked(spec['stage']);value,stage_ref=q.read(stage);need(stage_ref==spec['stage'],'native saved stage changed')
 parsed=q.inspect(value,w);need(parsed['kind']==spec['kind'] and parsed['claim']==spec['claim'],'native group kind/Claim differs from reviewed request')
 scope=load(checked(scope_ref));rows=[r for r in scope['observers'] if r['receipt']==spec['observerReceipt']]
 need(len(rows)==1,'native group has no exact retained observer');row=rows[0]
 job=load(checked(spec['job']));assignment=q.hash64(job['assignment'],w);w.integer(job['slot'],64)
 if parsed['kind'] in ('exec','original'):
  need(row['role']=='mine-series','EXEC/Original must originate from its actual native mining observer')
  manifest=load(checked(row['publicSources'][0]));matches=[j for j in manifest['assignments'] if j.get('assignment')==assignment]
  need(len(matches)==1 and matches[0].get('shared_exec') is False,'one literal independently authorized assignment required')
  attempt=Path(spec['job']['path']).parent
  need(matches[0]['request']==str(attempt/'registration-authority.json') and matches[0]['mine_request']==str(attempt/'miner-authority.json'),
       'native manifest authority paths differ from exact job')
  expected=Path(row['paths']['--outbox'])/assignment/('registration.json' if parsed['kind']=='exec' else 'original.json')
  need(stage==expected,'native group is not the retained manifest output')
  if parsed['kind']=='exec':
   need(len(parsed['exec']['records'])==1 and parsed['exec']['records'][0]['slot']==job['slot'],'individual EXEC registration slot differs')
 else:
  role=('g14-worker-' if parsed['kind']=='g14' else parsed['kind']+'-worker')
  need((row['role'].startswith(role) if parsed['kind']=='g14' else row['role']==role)
       and stage==Path(row['paths']['--output-packet']),'paid group is not that native follow observer output')
  command=load(checked(row['command']))['commands'][load(checked(row['scope']))['commandIndex']]['argv']
  need(command[command.index('--assignment')+1]==assignment,'native follower assignment differs from exact job')
 if parsed['job'] is not None:need(parsed['job']['slot']==job['slot'],'paid source slot differs from immutable job')
 for item in row['publicSources']:checked(item)
 need(parsed['genesis']==manifest['genesis'] if parsed['kind'] in ('exec','original') else True,'paid manifest genesis differs')
 need(job['genesis']==parsed['genesis'],'immutable job and saved stage network differ')
 original=None
 if parsed['kind'] in ('g14','final','award'):
  original_path=Path(spec['job']['path']).parent/'outbox'/assignment/'original.json'
  original_value,original_ref=q.read(original_path);original_packet=q.inspect(original_value,w)
  need(original_packet['kind']=='original' and original_packet['genesis']==parsed['genesis'],
       'historical follower needs its exact retained native Original')
  fields=('claim','attempt','close','slot','reservation')
  need(all(original_packet['job'][name]==parsed['job'][name] for name in fields)
       and original_packet['job']['slot']==job['slot'],'follower changes its original Claim, attempt, close, slot or reservation')
  original={'stage':original_ref,'projection':original_packet}
 return {'spec':spec,'observerScope':scope_ref,'projection':parsed,'job':job,'observer':row,'original':original}

def ancestry(c,g,observed,group):
 parsed=group['projection'];head=observed['checkpoint'];need(parsed['genesis']==head['genesis'],'native paid network differs')
 rows,pinned=g.selected_block(c,head,parsed['pinnedBlock'])
 need(pinned['verboseData']['selectedParentHash']==parsed['sourceParent'],'retained native stage source-parent linkage differs')
 source_rows,source=g.selected_block(c,head,parsed['sourceParent'])
 need(source['header']['blueScore']<pinned['header']['blueScore'],'native stage source is not earlier selected ancestry')
 return {'pinned':rows,'sourceParent':source_rows}

def selected_original_binding(c,g,w,observed,group):
 # Followers retain the original job; the live worker cohort only grants current
 # Common-TB1 duties. Native table212 R(Claim) is (selected Original, deadline).
 original=group['original'];need(original is not None,'follower Original binding missing')
 checked(original['stage']);parsed=group['projection'];saved=original['projection'];head=observed['checkpoint']
 need(saved['genesis']==parsed['genesis']==head['genesis'],'retained follower network differs from the selected source')
 source=g.public_rows(c,head);key=b'R'+w.hexbytes(parsed['claim'],64);raw=source['rows'].get(key)
 need(raw is not None and len(raw)==72,'authenticated selected Original receipt unavailable')
 block=raw[:64].hex();deadline=int.from_bytes(raw[64:],'little')
 need(deadline==group['job']['expiry'],'selected Original deadline differs from the immutable original job')
 replies,body=g.selected_block(c,head,block);actual={}
 for tx in body['transactions']:
  if tx['subnetworkId']==g.COINBASE:continue
  item=copy.deepcopy(tx);item['id']=w.transaction_id(item);item=w.core(item)
  need(item['id'] not in actual,'selected Original body repeats a transaction');actual[item['id']]=item
 need(all(actual.get(tx['id'])==tx for tx in saved['transactions']),
      'selected Original body differs from the exact retained signed group')
 return {'immutableJob':group['spec']['job'],'immutableAssignment':group['job']['assignment'],
  'currentWorkerAssignment':c['workerScope']['calendar']['assignment'],'originalStage':original['stage'],
  'originalBlock':block,'deadlineExclusiveDaa':deadline,'claim':parsed['claim'],
  'originalReference':saved['job'],'retainedParentStateProof':source['proofReference'],
  'sourceRow':{'keyHex':key.hex(),'valueHex':raw.hex()},'fourSelectedOriginalBodies':replies,
  'doesNotRebindJobOrChangeSignedTerms':True}

def native_group_review(c,g,w,q,observed,group):
 parsed=group['projection'];head=observed['checkpoint'];clock=observed['templateClocks'][0]
 deadline=parsed['deadlineExclusiveDaa']
 if parsed['kind']=='original':deadline=group['job']['expiry']
 if parsed['kind']=='award':deadline=group['job']['quoteEnd']+1
 need(type(deadline) is int and clock['daa']<deadline,'pending native group is outside its signed source deadline')
 descriptor=paid_group_descriptor(group)
 witness=c['producerPolicy'].group_evidence(observed,descriptor,w)
 proposal=observed['nativeProducerAdmission']['proposals'][witness['proposalIndex']]
 marker=parsed['marker']
 if parsed['kind']=='exec':marker=q.exec_projection(w.hexbytes(parsed['transactions'][0]['payload']),head['block'],w)['marker']
 native={'syntaxOnlyProjection':True,'ancestry':ancestry(c,g,observed,group),'candidateClock':clock,
  'expectedMarker':marker,'nativeProducerAdmission':witness,
  'semanticGate':'complete same-parent Node1 ordinary native proposal; actual selected admission and domain receipts still required'}
 if parsed['kind']=='original':
  encoded=(w.u32(4)+b''.join(w.encode(t) for t in parsed['transactions'])).hex()
  key=f"{head['block']}/{clock['blue']}/{clock['daa']}/{encoded}"
  replies=g.native_four(c,head,'getPalwFenceSchedule',{'view':'gc2-original-review-v1','key':key});r=replies[0]
  need(r['available'] and r['found'] and r['nowDaa']==head['daa'] and len(r['viewJson'])<=4096,'native complete Original review unavailable')
  detail=json.loads(r['viewJson'])
  need(detail=={'version':1,'point':head['block'],'candidateBlue':clock['blue'],'candidateDaa':clock['daa'],
   'claim':parsed['claim'],'canonicalAttempt':parsed['job']['attempt'],'signedTransactions':[signed_hash(t,w) for t in parsed['transactions']]},
   'native Original review changes exact signed packet, Claim, attempt or candidate')
  native['originalReview']=replies
 coinbases=[t for t in proposal['template']['block']['transactions'] if t['subnetworkId']==g.COINBASE]
 need(len(coinbases)==1,'complete native producer witness needs one coinbase')
 actual=q.coinbase_marker(coinbases[0],w)
 if marker is not None:need(actual==marker,'native producer witness marker differs from exact complete group')
 native['actualProducerMarker']=actual
 return native

def group_gate(c,g,b,w,q,observed,groups,authorizations,included):
 pool=observed['nodes'][0]['pool'];selected=observed['selectedTransactions'];selected_groups=[];reports=[]
 for group in groups:
  parsed=group['projection'];ids=set(parsed['transactionIds']);in_history=ids&set(included)
  need(not in_history or in_history==ids,'retained native group was partially included')
  pending=ids&set(pool);chosen=ids&set(selected)
  need(not pending or pending==ids,'native paid group is only partly present in the four mempools')
  need(not chosen or chosen==ids,'native producer anchor proposal selected only part of an exact paid group')
  if in_history:
   need(not pending and len({included[t] for t in ids})==1,'accepted group reappeared or split across selected edges');continue
  need(pending==ids,'retained submitted group disappeared before selected inclusion')
  clock=observed['templateClocks'][0];deadline=parsed['deadlineExclusiveDaa']
  if parsed['kind']=='original':deadline=group['job']['expiry']
  if parsed['kind']=='award':deadline=group['job']['quoteEnd']+1
  need(type(deadline) is int and clock['daa']<deadline,'pending native paid group reaches its signed DAA deadline; hold without re-signing')
  if parsed['kind']=='exec':
   close=parsed['exec']['round']['closeBlue']
   need(clock['blue']<=close,'native EXEC reaches its signed blue close')
   if clock['blue']==close:
    need(chosen==ids and observed['nativeProducerAdmission']['selection']['requiredTransactionId'] in ids,
         'exact EXEC close requires its complete witnessed group and native permit anchor')
  for tx in parsed['transactions']:
   need(dict(pool[tx['id']],id=tx['id'])==tx,'four-peer pending bytes differ from actual saved native stage')
   need(authorizations[tx['id']]['kind']=='reviewed-paid-primary'
        and authorizations[tx['id']]['group']==paid_group_descriptor(group),'paid primary lacks its exact typed group authority')
  report={'stage':group['spec']['stage'],'kind':parsed['kind'],'claim':parsed['claim'],'ids':parsed['transactionIds'],
          'selectedInAnchorProposal':bool(chosen),'nativeReview':native_group_review(c,g,w,q,observed,group)}
  if parsed['kind'] in ('g14','final','award'):report['selectedOriginalBinding']=selected_original_binding(c,g,w,observed,group)
  if chosen:selected_groups.append(group)
  reports.append(report)
 need(len(selected_groups)<=1,'one paid primary marker group per actual native proposal')
 return reports

def past_chain(c,g,b,w,q,first,origin,edges,issued,included):
 chain=[];previous=origin['block'];actual_issued={};actual_included={}
 for index,item in enumerate(edges):
  result=load(checked(item));before=load(checked(result['before']));after=load(checked(result['after']))
  need(before['checkpoint']['block']==previous and after['checkpoint']['parent']==previous
   and after['checkpoint']['blue']==before['checkpoint']['blue']+1
   and after['checkpoint']['daa']==before['templateClocks'][0]['daa'],'historical native direct edge differs')
  actual,order,_=paid_edge_body(c,g,b,w,q,before,after,result,actual_included)
  replies,block=g.selected_block(c,first['checkpoint'],after['checkpoint']['block']);selected={};selected_order=[]
  for raw in block['transactions']:
   if raw['subnetworkId']==g.COINBASE:continue
   t=w.core(raw);need(w.transaction_id(t)==t['id'] and t['id'] not in selected,'historical selected transaction ID repeats or differs')
   selected[t['id']]={k:t[k] for k in w.CORE_KEYS-{'id'}};selected_order.append(t['id'])
  need(selected==actual and selected_order==order,'actual historical selected body differs from native receipt')
  retain_observed_bytes(before,actual_issued)
  for txid in order:
   need(txid not in actual_included and actual_issued[txid]==actual[txid],'historical carrier included twice or changed')
   actual_included[txid]=index
  previous=after['checkpoint']['block'];chain.append(previous)
 need(previous==first['checkpoint']['block'] and actual_issued==issued and actual_included==included,'continuation does not end at actual held parent')
 replies=g.native_four(c,first['checkpoint'],'getVirtualChainFromBlock',{'startHash':origin['block'],'includeAcceptedTransactionIds':True})
 need(not replies[0]['removedChainBlockHashes'] and replies[0]['addedChainBlockHashes']==chain,'retained chain changed or has unreviewed edges')
 return {'fourNodeHistory':replies,'edgeCount':len(edges),'actualAllIncludedBytesRechecked':True,
         'observedUnincludedBytesGrantNoAdmission':True,'actualPaidGroupAtomicityAndMarkersRechecked':True}

def history(c,p,g,b,w,q):
 if p['previousOperation'] is None:
  return {'originParent':p['parent'],'edges':[],'issued':{},'included':{},'authorizations':{},'groups':[],'intents':{},'operations':[],'addresses':[]}
 current=p['previousOperation'];chain=[]
 for _ in range(32):
  op=load(checked(current));old_plan=load(checked(op['plan']));validate_plan(old_plan,g,b)
  need(op['schema']=='same-claim-native-paid-group-advance-operation-v1' and op['helper']==ref(Path(__file__).resolve())
   and op['candidate']==c['candidate'] and op['runtimeContext']==p['runtimeContext'] and op['status'] in ('PASS','HELD_INCOMPLETE')
   and op['permitAbsent'] and op['floorParentAbsent'],'unrecognized retained partial paid operation')
  need(op['workerAssignment']==c['workerScope']['calendar']['assignment'],'continuation crosses a cohort; complete it before a new worker scope')
  previous_scope=load(checked(old_plan['workerScope']))
  need(previous_scope['gc2Contracts']==c['workerScope']['gc2Contracts']
       and previous_scope['gc2Groups']==c['workerScope']['gc2Groups'],
       'partial paid continuation changes exact installed GC2 contract or authority')
  chain.append((current,op,old_plan))
  if old_plan['previousOperation'] is None:break
  current=old_plan['previousOperation']
 else:raise RuntimeError('paid continuation lineage exceeds32 finite operations')
 chain.reverse();edges=[];groups=[];intents={};origin=chain[0][2]['parent']
 for item,op,old_plan in chain:
  need(op['edges']==edges+op['newEdges'] and op['originParent']==origin,'partial operation changed previous edge prefix')
  need(not edges or old_plan['parent']=={k:load(checked(load(checked(edges[-1]))['after']))['checkpoint'][k] for k in ('block','blue','daa')},
       'continuation parent differs from last retained edge')
  if old_plan['group'] is not None:groups.append(group_binding(old_plan['group'],old_plan['observerScope'],w,q))
  for intent in old_plan['transactions']:
   need(intent['txid'] not in intents,'paid intent repeated across separate plans');intents[intent['txid']]=intent
  need(op['groups']==groups and op['ordinaryIntents']==intents,'partial operation changed native authorities')
  edges=op['edges']
 last=chain[-1][1];after=load(checked(last['after']))
 need({k:after['checkpoint'][k] for k in ('block','blue','daa')}==p['parent'],'partial continuation must start at its actual held source')
 need(last['beforeBlue']==p['beforeBlue'] and last['beforeDaa']==p['beforeDaa'],'partial continuation must preserve exclusive signed bounds')
 return {'originParent':origin,'edges':edges,'issued':last['issuedTransactions'],'included':last['includedTransactions'],
  'authorizations':last['authorizations'],'groups':groups,'intents':intents,'operations':[v[0] for v in chain],
  'previousAfter':after,'futureState':last['futureState'],'addresses':sorted({a for _,_,plan in chain for a in plan['addresses']})}

def verify_new_group(c,p,scope,h,w,q):
 if p['group'] is None:return
 group=group_binding(p['group'],p['observerScope'],w,q);parsed=group['projection']
 if parsed['kind'] in ('exec','original'):
  need(group['job']['assignment']==c['workerScope']['calendar']['assignment'],'new EXEC/Original belongs to another actual cohort')
 else:
  need(parsed['kind'] in ('g14','final','award') and group['original'] is not None,
       'only exact native selected-Original followers may retain an older assignment')
 need(set(parsed['transactionIds'])=={v['txid'] for v in p['transactions']},'new native group differs from exact fee intents')
 for intent in p['transactions']:
  need(p['group']['stage'] in intent['publicEvidence'] and p['group']['observerReceipt'] in intent['publicEvidence']
       and p['group']['job'] in intent['publicEvidence'],'each native fee needs its exact stage, publisher and immutable job evidence')
  need(intent['txid'] not in h['intents'],'a prior signed paid group cannot be declared new')
  h['intents'][intent['txid']]=intent
 h['groups'].append(group)
 claims={v['projection']['claim'] for v in h['groups'] if v['projection']['claim'] is not None}
 need(len(claims)<=1,'finite paid continuation changes the target Claim')
 need(len(h['groups'])<=8 and len(h['intents'])<=64,'bounded same-Claim group budget exceeded')

def state(c):
 return {key:copy.deepcopy(c.get(key)) for key in ('roleFreezeConfirmed','certifiedForCho','selectedSuccessorConfirmed')}
def actual_markers(after,before,q,w,g,actual):
 reports=[];selected=[]
 for group in before.get('paidGroupReviews',[]):
  ids=set(group['ids']);chosen=ids&set(actual)
  need(not chosen or chosen==ids,'actual selected paid group is incomplete')
  if not chosen:continue
  selected.append(group)
  wanted=group['nativeReview']['expectedMarker'];found=[]
  for row in after['nodes']:
   coins=[t['transaction'] for t in row['body']['transactions'] if t['transaction']['subnetworkId']==g.COINBASE]
   need(len(coins)==1,'actual paid child coinbase differs');marker=q.coinbase_marker(coins[0],w);found.append(marker)
   if wanted is not None:need(marker==wanted,'actual selected child changed native paid marker')
  need(all(value==found[0] for value in found),'four actual selected paid markers differ')
  reports.append({'stage':group['stage'],'ids':group['ids'],'expected':wanted,'actualFour':found})
 need(len(selected)<=1,'actual native body includes multiple paid marker groups')
 return reports

def paid_group_descriptor(group):
 return {'stage':group['spec']['stage'],'kind':group['projection']['kind'],
         'ids':group['projection']['transactionIds']}

def retain_observed_bytes(before,issued):
 for txid,tx in before['nodes'][0]['pool'].items():
  need(txid not in issued or issued[txid]==tx,'previously observed signed carrier bytes changed')
  issued[txid]=copy.deepcopy(tx)

def paid_edge_body(c,g,b,w,q,before,after,result,included):
 need(result['status']=='PASS' and result['nativeOrdinaryPermitOnly'] is True
      and result['receiptProducer']=={'path':str(WORKERS),'sha256':WORKERS_SHA}
      and result['bodySelectionPolicy']==c['producerPolicy'].POLICY,'unrecognized native producer edge receipt')
 allowed,required=c['producerPolicy'].allowed_body(before,b,w,included)
 actual,order=c['producerPolicy'].actual_body(after,allowed,required,w,included,before.get('paidGroupReviews',[]))
 need(result['actualTransactions']==actual and result['actualTransactionIds']==order
      and result['requiredTransactionId']==required and result['reviewedProposalIds']==before['selectedTransactionOrder']
      and result['proposalMatchedActualBody']==(actual==before['selectedTransactions'] and order==before['selectedTransactionOrder']),
      'actual paid edge bytes/order/anchor differ from authenticated receipt')
 wanted={'sink':before['checkpoint']['block'],'daa':before['nodes'][0]['virtualDaa']}
 if required is not None:wanted['transactionId']=required
 need(result['permit'] is not None and result['permit']['value']==wanted,'retained native permit anchor differs')
 markers=actual_markers(after,before,q,w,g,actual)
 need(result['actualPaidMarkers']==markers,'actual paid marker receipt differs')
 return actual,order,markers

def record_paid_inclusion(c,g,b,w,q,before,after,receipt,issued,included,edge_index):
 result=load(checked(receipt));actual,order,markers=paid_edge_body(c,g,b,w,q,before,after,result,included)
 retain_observed_bytes(before,issued)
 for txid in order:
  need(txid not in included and issued[txid]==actual[txid],'native carrier included twice or changed')
  included[txid]=edge_index
 return markers

def prepare_context(p,g,b,w,k,o,q,out):
 base=worker_plan(p,g,b);c=b.context(g.normal_plan(base,b),b.module());base=g.scope_context(c,base,b,w,k)
 b.newdir(out);c['evidenceOut']=out
 source=q.validate_source(c['candidateValue']);wire_sources=w.validate_source(c['candidateValue'])
 observers,_=o.validate_scope(c,p['observerScope']);c['driver']=o.scoped_driver(c,p['observerScope'])
 h=history(c,p,g,b,w,q);verify_new_group(c,p,observers,h,w,q)
 base['addresses']=sorted(set(base['addresses'])|set(h['addresses']));need(len(base['addresses'])<=64,'historical paid public address bound exceeded')
 need(len(h['edges'])+p['children']<=256,'one same-cohort paid continuation is bounded to256 actual selected edges')
 if 'futureState' in h:c.update(h['futureState'])
 static=c['m'].static_inputs();permit_rule=b.native_permit_rule(c)
 c.update(nativePermitRule=permit_rule,actualIncluded=h['included'],retainedPrimaryIntents=h['intents'],nativePaidGroups=h['groups'],
          nativePaidGroupDescriptors=[paid_group_descriptor(group) for group in h['groups']])
 c['paidGroupActualMarkers']=lambda after,before,actual:actual_markers(after,before,q,w,g,actual)
 return base,c,source,wire_sources,observers,h,static,permit_rule

def main():
 a=argparse.ArgumentParser(description=__doc__);a.add_argument('mode',choices=('review','execute'))
 for name in ('plan','review'):a.add_argument('--'+name,type=Path);a.add_argument('--'+name+'-sha256')
 a.add_argument('--out',type=Path,required=True);args=a.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin' and args.plan and args.plan_sha256,'authorized Mac and exact prepared plan required')
 g,b,w,k,o,q=boot();plan_ref={'path':str(args.plan),'sha256':args.plan_sha256};p=validate_plan(load(checked(plan_ref)),g,b)
 base,c,source,wire_sources,observers,h,static,permit_rule=prepare_context(p,g,b,w,k,o,q,args.out)
 issued=h['issued'];included=h['included'];authorized=h['authorizations'];edges=h['edges'];new_edges=[];groups=h['groups'];primary=h['intents']
 c.update(gc2ReadAuthorities=authorized,gc2ReadPrimary=primary)
 miner=None;cleanup=[];failure=None;reason='maximum_new_children_held'
 with ExitStack() as locks:
  for path in (b.REPO/'target/.palw-native-validation.lock',b.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(b.FLOOR);scan=c['driver'].scan_operators(c['recovery'])
  first=g.observe(c,base,b,w,issued,queries=p['queriesBefore'],full=True)
  c['runtimeOwner'].preserve(c['protectedTrees'],first['protected'])
  need({key:first['checkpoint'][key] for key in ('block','blue','daa')}==p['parent'],'actual paid parent differs')
  if edges:past=save(args.out/'retained-chain-recheck.json',past_chain(c,g,b,w,q,first,h['originParent'],edges,issued,included))
  else:b.body_matches(first,{});past=None
  if 'previousAfter' in h:
   need(all(first[key]==h['previousAfter'][key] for key in ('checkpoint','clock','processes')),'held partial source/process/clock changed')
  first['edgeAuthorizations']=g.authorize(c,base,b,w,k,first,primary,authorized,included)
  first['paidGroupReviews']=group_gate(c,g,b,w,q,first,groups,authorized,included)
  first['boundaryReview']=g.future_boundary(c,base,b,w,k,first,authorized,included,edges)
  first_ref=save(args.out/'before.json',first)
  common={'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'runtimeContext':p['runtimeContext'],'candidate':c['candidate'],
   'workerScope':p['workerScope'],'observerScope':p['observerScope'],'before':first_ref,'nativePermitRule':permit_rule,
   'staticInputs':static,'nativeSources':source,'wireSources':wire_sources,'retainedChain':past,'observerReview':scan}
  if args.mode=='review':
   result=save(args.out/'review.json',dict(common,schema='same-claim-native-paid-group-advance-review-v1',status='PASS',
    groups=groups,ordinaryIntents=primary,maximumNewChildren=p['children'],runtimeOperations=0,domainSettlementVerified=False))
   print(json.dumps({'review':result,'runtimeOperations':0}),flush=True);return
  need(args.review and args.review_sha256,'exact completed read-only group review required')
  review_ref={'path':str(args.review),'sha256':args.review_sha256};review=load(checked(review_ref))
  need(review['schema']=='same-claim-native-paid-group-advance-review-v1' and review['status']=='PASS'
   and all(review[key]==common[key] for key in ('helper','plan','runtimeContext','candidate','workerScope','observerScope','nativePermitRule','staticInputs','nativeSources','wireSources'))
   and review['groups']==groups and review['ordinaryIntents']==primary,'actual group review binding changed')
  old=load(checked(review['before']))
  need(all(old[key]==first[key] for key in ('checkpoint','clock','processes')),'reviewed paid source/process/clock changed')
  c['runtimeOwner'].preserve(old['protected'],first['protected'])
  save(args.out/'intent.json',dict(common,review=review_ref,maximumNewChildren=p['children'],helperSignatures=0,helperSubmissions=0))
  after=first;start=time.monotonic();phase='prepared'
  try:
   c['common'].install_interrupt_cleanup();env=c['runtimeOwner'].runtime_env(c)
   command=[sys.executable,'-Bu',str(b.V/'metal_devnet.py')]
   save(args.out/'miner-intent.json',{'command':command,'environment':env,'cwd':str(b.REPO),'staticInputs':static,'nativePermitRule':permit_rule})
   with (args.out/'miner.log').open('xb') as log:
    miner=subprocess.Popen(command,cwd=b.REPO,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
   save(args.out/'miner-started.json',{'pid':miner.pid,'command':command})
   for count in range(1,p['children']+1):
    phase='reviewing-paid-edge-'+str(count);need(miner.poll() is None,'owned normal miner exited')
    if time.monotonic()-start>=p['maxWallSeconds']:reason='wall_budget_held';break
    before=first if count==1 else g.observe(c,base,b,w,issued)
    _,active=o.validate_scope(c,p['observerScope'])
    before['observerPulse']={'activePids':sorted(active),'sourceAncestry':o.selected_sources(c,observers['observers'])}
    c['runtimeOwner'].preserve(after['protected'],before['protected'])
    for group in groups:checked(group['spec']['stage'])
    before['edgeAuthorizations']=g.authorize(c,base,b,w,k,before,primary,authorized,included)
    before['paidGroupReviews']=group_gate(c,g,b,w,q,before,groups,authorized,included)
    before['boundaryReview']=g.future_boundary(c,base,b,w,k,before,authorized,included,edges)
    c['driver'].disk_guard(b.FLOOR)
    retain_observed_bytes(before,issued)
    phase='pacing-paid-edge-'+str(count)
    receipt,after=g.advance_edge(c,base,b,w,before,count,args.out,env,issued);edges.append(receipt);new_edges.append(receipt)
    markers=record_paid_inclusion(c,g,b,w,q,before,after,receipt,issued,included,len(edges)-1)
    save(args.out/f'inclusion-{count:04d}.json',{'edge':receipt,'included':included,'actualPaidMarkers':markers})
    print(json.dumps({'edge':count,'receipt':receipt,'checkpoint':after['checkpoint']}),flush=True)
    done=set(primary)<=set(included) and all(index+2<len(edges) for index in included.values())
    if count>=p['minimumChildren'] and done and after['nodes'][0]['pool']=={}:reason='paid_and_worker_proof_tails_complete';break
    cho=g.cho_progress(authorized,included,len(edges))
    if cho is not None and cho['childrenAfter']==2:reason='certified_successor_boundary';break
  except BaseException as error:
   failure={'phase':phase,'type':type(error).__name__,'error':str(error)};reason='held_for_fresh_native_group_review'
  finally:
   try:cleanup.append({'permit':c['m'].park_permit(args.out,'final')})
   except BaseException as error:cleanup.append({'permitCleanupError':str(error)})
   try:cleanup.append({'minerExit':c['m'].stop_owned(miner,'owned native paid-group miner')})
   except BaseException as error:cleanup.append({'minerStopError':str(error)})
   save(args.out/'miner-result.json',{'pid':None if miner is None else miner.pid,'cleanup':cleanup})
  c['driver'].scan_operators(c['recovery']);c['m'].absent(b.V/'heartbeat-permit.json');c['m'].absent(b.V/'floor-parent')
  final=g.observe(c,base,b,w,issued,templates=False,full=True)
  c['runtimeOwner'].preserve(after['protected'],final['protected'])
  need(final['checkpoint']==after['checkpoint'],'head moved after owned miner was held')
  proof=None;complete={};native_effects=[];proof_error=None
  try:
   proof_plan=dict(base,parent=h['originParent'])
   proof,complete=g.acceptance_proof(c,proof_plan,b,first,final,edges,issued,included,authorized,args.out)
   native_effects=g.final_native_effects(c,base,b,w,k,final,authorized,included,edges,complete)
  except BaseException as error:proof_error={'type':type(error).__name__,'error':str(error)}
  good=(failure is None and proof_error is None and reason=='paid_and_worker_proof_tails_complete'
    and set(primary)<=set(complete) and all(complete.values()) and final['nodes'][0]['pool']=={})
  closing=g.observe(c,base,b,w,issued,templates=False,queries=p['queriesAfter'] if good else (),full=True)
  need(all(closing[key]==final[key] for key in ('checkpoint','clock','processes')),'source moved during paid acceptance proof')
  c['runtimeOwner'].preserve(final['protected'],closing['protected']);final=closing
  if final['nodes'][0]['pool']:good=False;reason='new_native_pending_needs_fresh_group_review'
  additions=c['runtimeOwner'].preserve(first['protected'],final['protected'])
  result=save(args.out/'operation.json',dict(common,schema='same-claim-native-paid-group-advance-operation-v1',
   status='PASS' if good else 'HELD_INCOMPLETE',review=review_ref,after=save(args.out/'after.json',final),
   originParent=h['originParent'],workerAssignment=c['workerScope']['calendar']['assignment'],
   beforeBlue=p['beforeBlue'],beforeDaa=p['beforeDaa'],groups=groups,ordinaryIntents=primary,
   edges=edges,newEdges=new_edges,previousOperations=h['operations'],issuedTransactions=issued,
   includedTransactions=included,authorizations=authorized,futureState=state(c),
   selectedChildren=len(new_edges),totalSelectedChildren=len(edges),transactionProof=proof,
   completeProofTailByTransaction=complete,nativeDutyEffects=native_effects,newJournalRecords=additions,
   completedRequestedTarget=good,proofTailComplete=good,stopReason=reason,failure=failure,proofError=proof_error,
   pendingNeedsSeparateReview=sorted(final['nodes'][0]['pool']),permitAbsent=True,floorParentAbsent=True,
   helperClockWrites=0,headerOrDaaOverrides=0,helperSignatures=0,helperTransactionSubmissions=0,
   automaticRetry=False,resignOnIncomplete=False,actualSettlement='NOT_INFERRED'))
  print(json.dumps({'operation':result,'status':'PASS' if good else 'HELD_INCOMPLETE','checkpoint':final['checkpoint']}),flush=True)
if __name__=='__main__':main()
