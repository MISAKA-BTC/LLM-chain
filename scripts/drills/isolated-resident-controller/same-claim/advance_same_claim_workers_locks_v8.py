#!/opt/homebrew/bin/python3
"""Bounded Gen5 normal pacing with exact ordinary intents and native worker fees.
Every edge reviews the actual four-peer mempool and native template subset.
Only existing native workers publish/sign packets. This helper never does so.
Unknown source/bytes/authority cause a held incomplete receipt, never re-signing.
"""
from __future__ import annotations
import argparse,copy,fcntl,hashlib,importlib.util,json,os,re,subprocess,sys,time
from contextlib import ExitStack,closing
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=EV.parent/'mac-devnet-short-court-rolling-three';V=F/'variable-clock'
BASE=EV/'advance_same_claim_current_locks_v6.py';BASE_SHA='b1cc4021f515e9dbd8a1845334d580581e604be8dc9dfc75cbb5bdf485afc11e'
WIRE=EV/'native_worker_wire.py';WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
PACKETS=EV/'native_worker_packets.py';PACKETS_SHA='68a4ebb690f976f97a2d6b71f937f7e6ffc034ea87c53fdc2685132c7b670a21'
RETRY=EV/'pace_to_native_read_retry_v1.py';RETRY_SHA='dd4fe8c13c4e90b3c5b532e13bbfa8edf67996f7d49a1edaf448485c8f538826'
SCOPE=EV/'prepare_native_worker_scope_locks_v6.py';SCOPE_SHA='f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e'
COINBASE='01'+'00'*19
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
 n=copy.deepcopy(p);n.pop('workerScope');n.pop('minimumChildren');n['schema']='same-claim-current-normal-advance-plan-v1'
 n['children']=p['minimumChildren'];b.validate_plan(n)
 return n
def validate_plan(p,b):
 need(set(p)==b.PLAN_KEYS|{'workerScope','minimumChildren'}
      and p['schema']=='same-claim-native-worker-advance-plan-v1','exact mixed native-worker plan required')
 need(type(p['minimumChildren']) is int and type(p['children']) is int
      and 3<=p['minimumChildren']<=p['children']<=16,'finite3..16 proof-tail budget required')
 normal_plan(p,b)
 need(p['beforeBlue']<=5750,'Gen5 worker mode must stop strictly before ROLE5750')
 need(p['stopAtDaa'] is None,'Gen5 mixed mode supports only the finite proof-tail target')
 return p

def scope_context(c,p,b,w,k):
 s=load(checked(p['workerScope']))
 need(s['schema']=='same-claim-native-worker-scope-v1' and s['status']=='PREPARED_NOT_ADVANCED'
      and s['helper']=={'path':str(SCOPE),'sha256':SCOPE_SHA}
      and s['runtimeHelper']=={'path':str(b.CONTEXT),'sha256':b.CONTEXT_SHA}
      and s['runtimeContext']==p['runtimeContext'] and s['candidate']==c['candidate'],'worker scope runtime lineage differs')
 checked(s['helper']);checked(s['runtimeHelper']);checked(s['cohortConfig']);checked(s['preparationHelper'])
 for item in s['dependencies']:checked(item)
 need(s['packetParser']=={'path':str(PACKETS),'sha256':PACKETS_SHA}
      and s['nativeSources']==w.validate_source(c['candidateValue']),'worker codec/native source binding differs')
 need(s['calendar']['epoch']==5 and s['allowedPurposeOrdinals']==[0,1] and s['allowedLocalPaidPackets'] is False
      and s['maximumWorkerTransactions']==61 and s['maximumFeePerWorkerSompi']==700000
      and s['maximumAll61FeeSompi']==42700000,'worker authority exceeds the explicit61-duty budget')
 need(s['beforeBlue']==p['beforeBlue']<=min(5750,s['calendar']['rounds'][2]['blue'][0])
      and s['beforeDaa']==p['beforeDaa']<=s['calendar']['rounds'][2]['releaseFromDaa']
      and {name:s['source'][name] for name in ('block','blue','daa')}==p['parent'],'worker scope source/bounds differ')
 evidence=load(checked(s['sourceEvidence']));proof=load(checked(s['sourceProof']))
 need(evidence['before']['checkpoint']==evidence['after']['checkpoint']==s['source']
      and evidence['allFourRowsEqual'] and evidence['allFourPublicCoinsEqual']
      and proof['available'] and proof['collection']=='kernel-aux-v32'
      and proof['blockHash']==proof['header']['hash']==s['source']['block'],'native worker source evidence differs')
 helpers={Path(v['path']).name:v for v in s['dependencies']}
 source=module(checked(helpers['same_claim_orchestrator.py']),helpers['same_claim_orchestrator.py']['sha256'],'worker_native_source_reader')
 class Retained:
  def call(self,method,args):
   need(method=='getPalwStateProof' and args=={'blockHash':s['source']['block'],'collection':'kernel-aux-v32'},'unexpected retained proof read')
   return proof
 rows=source.read_rows(Retained(),s['source'])
 need(source.decode_calendar(rows)==s['calendar'] and k.stage_reservation(rows,s['calendar']['assignment'])==s['stageReservation']
      and s['stageReservation']['eventLinked'] is True,'native selected contract differs from worker scope')
 coins=evidence['publicCoinsByNode'];need(len(coins)==4 and all(v==coins[0] for v in coins),'four source fee inventories differ')
 entries={};fee_groups={}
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
  for entry in group['entries']:
   need(entry['node']==n and entry['maximumFeeSompi']==700000 and entry['outpoint'] not in entries,'worker fee point reused')
   if entry['sourceCoin'] is not None:
    need(all(entry['sourceCoin'] in values for values in coins)
         and entry['sourceCoin']['address']==group['payerAddress']
         and entry['sourceCoin']['utxoEntry']['scriptPublicKey']==group['payerScriptPublicKey'],'worker source coin differs')
   entries[entry['outpoint']]=(entry,group)
  fee_groups[n]=group
 need(len(entries)==61 and set(fee_groups)==set(range(1,5)),'exact61 named fee slots required')
 c.update(workerScope=s,workerEntries=entries,workerGroups=fee_groups)
 actual=copy.deepcopy(p);actual['addresses']=sorted(set(p['addresses'])|{v['payerAddress'] for v in s['fees']})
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

def observe(c,p,b,w,issued,*,templates=True,queries=()):
 # Read-only convergence retries never produce a block or publish a packet.
 for attempt in range(5):
  try:
   native=pool_state(c,w);pool=native['pool'];txs=copy.deepcopy(issued)
   for txid,value in pool.items():
    wire={name:value['transaction'][name] for name in w.CORE_KEYS-{'id'}}
    need(txid not in txs or txs[txid]==wire,'previously retained native transaction bytes changed')
    txs[txid]=wire
   result=b.observe(c,p,pool_ids=list(pool),txs=txs,full=True,queries=queries)
   need(result['checkpoint']['block']==native['sink'],'source changed between native observations')
   templates_=[];selected=[];clocks=[]
   top=load(checked(c['topology']))
   pay=next(a.split('=',1)[1] for a in top['node'][0]['argv'] if a.startswith('--palw-heartbeat-miner-address='))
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
   need(not templates or all(v==selected[0] for v in selected),'four native template transaction bytes/order differ')
   need(pool_state(c,w)==native,'native mempool changed during edge review')
   result.update(poolFees={txid:v['fee'] for txid,v in pool.items()},
     selectedTransactions=selected[0]['body'] if templates else None,
     selectedTransactionOrder=selected[0]['order'] if templates else None,templateClocks=clocks)
   if templates:
    for row,t in zip(result['nodes'],templates_,strict=True):row['template']=t
   return result
  except RuntimeError as error:
   if attempt==4 or not any(s in str(error) for s in ('mempool','mempools','missing, unexpected','template transaction bytes/order')):raise
   time.sleep(.2)
 raise AssertionError('unreachable observation retry')

def selected_block(c,head,block):
 results=native_four(c,head,'getBlock',{'hash':block,'includeTransactions':True});value=results[0]['block']
 need(value['header']['hash']==block and value['verboseData']['isChainBlock'] and not value['verboseData']['isHeaderOnly']
      and value['header']['blueScore']<=head['blue'],'native source is not a selected ancestor')
 return results,value

def native_eligibility(c,observed,tx,entry,group,packet,b,w,k):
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

def authorize(c,p,b,w,k,observed,primary,all_authorized,included):
 txs=observed['nodes'][0]['transactions'];pool=observed['nodes'][0]['pool'];selected=observed['selectedTransactions'];proofs={}
 reads={v['outpoint']:v for v in observed['nodes'][0]['backing']['outpoints']} if observed['nodes'][0]['backing'] else {}
 for txid,t in pool.items():
  tx=dict(t,id=txid);w.encode(tx)
  if txid in primary:
   before=copy.deepcopy(observed);plan=copy.deepcopy(p);plan['transactions']=[primary[txid]]
   b.validate_funding(plan,before);need(observed['poolFees'][txid]==primary[txid]['feeSompi'],'native ordinary fee differs')
   proofs[txid]={'kind':'reviewed-ordinary','intent':primary[txid]}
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
  native=native_eligibility(c,observed,tx,entry,group,packet,b,w,k) if txid in selected else None
  proofs[txid]={'kind':'native-worker','node':entry['node'],'journal':journal,'packet':packet,
                'currentTurnNativeEligibility':native,'deferredByNativeTemplate':txid not in selected}
 for txid in selected:
  need(txid in proofs and txid not in included,'native template repeats or lacks authorized inclusion')
 for txid,value in proofs.items():
  if txid in all_authorized:
   old=all_authorized[txid]
   need(old['kind']==value['kind'] and (old['kind']!='native-worker' or old['journal']==value['journal']),
        'native carrier authority changed across deferred edges')
  all_authorized[txid]=value
 return proofs

def advance_edge(c,p,b,w,before,index,out,env,issued):
 directory=out/f'edge-{index:04d}';directory.mkdir(mode=0o700)
 bounds=b.bound(p,before['checkpoint'],before['templateClocks']);expected=before['selectedTransactions']
 save(directory/'before.json',before);c['m'].save_bytes(directory/'clock-before.json',(V/'clock.json').read_bytes())
 save(directory/'nonce-before.json',c['common'].inventory(V/'nonce'))
 controller=c['runtimeOwner'].paced_controller(c);checked(controller['controller'])
 controller=module(RETRY,RETRY_SHA,'worker_clock_read_retry').controller(controller);checked(controller['controller'])
 command=[sys.executable,'-B',controller['controller']['path'],*controller['arguments'],'--blocks','1','--before-blue',str(bounds['beforeBlue'])]
 if expected:command+=['--require-transaction',sorted(expected)[0]]
 save(directory/'intent.json',{'command':command,'parent':before['checkpoint'],'nativeNext':before['templateClocks'],
     'expectedBodyIds':before['selectedTransactionOrder'],'bounds':bounds,'clockWriter':controller['controller'],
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
 if expected:wanted['transactionId']=sorted(expected)[0]
 need(permit is not None and permit['value']==wanted,'native one-edge permit changed')
 after=observe(c,p,b,w,issued,templates=False)
 save(directory/'after.json',after)
 need(after['checkpoint']['parent']==before['checkpoint']['block'] and after['checkpoint']['blue']==before['checkpoint']['blue']+1
      and after['checkpoint']['daa']==before['templateClocks'][0]['daa'],'native child differs from reviewed direct edge')
 b.body_matches(after,expected)
 need(after['clock']['timestampMs']>=before['clock']['timestampMs'],'normal clock moved backwards')
 c['runtimeOwner'].preserve(before['protected'],after['protected'])
 c['m'].save_bytes(directory/'clock-after.json',(V/'clock.json').read_bytes())
 save(directory/'nonce-after.json',c['common'].inventory(V/'nonce'))
 receipt=save(directory/'result.json',{'status':'PASS','before':ref(directory/'before.json'),'after':ref(directory/'after.json'),
  'permit':permit,'actualTransactionIds':before['selectedTransactionOrder'],'pacerLog':ref(directory/'pacer.log'),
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
 public=[]
 for txid,done in complete.items():
  if not done:continue
  t=issued[txid]
  for i in t['inputs']:need(not reads[token(i['previousOutpoint'])]['present'],'accepted carrier input remains unspent')
  for index,o in enumerate(t['outputs']):
   r=reads[txid+':'+str(index)]
   need(r['present'] and not r['isCoinbase'] and r['amount']==o['value']
        and f"{r['scriptVersion']:04x}"+r['scriptHex']==o['scriptPublicKey'],'accepted carrier output differs')
   public.append(b.public_coin(r,final['nodes'][0]['publicUtxos']))
 value={'schema':'same-claim-native-worker-acceptance-proof-v1','status':'PASS','fourNodeAcceptance':reports,
        'included':included,'completeProofTailByTransaction':complete,'publicOutputs':public,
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
 static=c['m'].static_inputs();permit_rule=b.native_permit_rule(c)
 primary={v['txid']:v for v in p['transactions']};issued={};authorizations={};included={};edges=[];miner=None
 with ExitStack() as stack:
  for path in (b.REPO/'target/.palw-native-validation.lock',b.LIVE/'r13-operations/fleet.lock'):
   f=stack.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(b.FLOOR);c['driver'].scan_operators(c['recovery'])
  first=observe(c,p,b,w,issued,queries=p['queriesBefore'])
  c['runtimeOwner'].preserve(c['protectedTrees'],first['protected'])
  need({key:first['checkpoint'][key] for key in ('block','blue','daa')}==p['parent'],'actual initial parent differs')
  b.body_matches(first,{})
  need(set(primary)<=set(first['nodes'][0]['pool']),'explicit submitted ordinary transaction missing from all4 mempools')
  for txid,intent in primary.items():
   b.validate_funding(dict(p,transactions=[intent]),first)
  first['edgeAuthorizations']=authorize(c,p,b,w,k,first,primary,authorizations,included);b.bound(p,first['checkpoint'],first['templateClocks'])
  if a.mode=='review':
   b.newdir(a.out);r=save(a.out/'review.json',{'schema':'same-claim-native-worker-advance-review-v1',
    'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'workerScope':p['workerScope'],'candidate':c['candidate'],
    'before':save(a.out/'before.json',first),'nativePermitRule':permit_rule,'staticInputs':static,
    'runtimeContext':p['runtimeContext'],'runtimeOperations':0,'newWorkerEligibility':'Fresh native review before each actually selected edge',
    'minimumChildren':p['minimumChildren'],'maximumChildren':p['children']})
   print(json.dumps({'review':r,'runtimeOperations':0}),flush=True);return
  need(a.review and a.review_sha256,'exact prior review required');review_ref={'path':str(a.review),'sha256':a.review_sha256}
  review=load(checked(review_ref))
  need(review['schema']=='same-claim-native-worker-advance-review-v1' and review['helper']==ref(Path(__file__).resolve())
       and review['plan']==plan_ref and review['workerScope']==p['workerScope'] and review['candidate']==c['candidate']
       and review['nativePermitRule']==permit_rule and review['staticInputs']==static,'mixed review binding differs')
  prior=load(checked(review['before']))
  need(prior['checkpoint']==first['checkpoint'] and prior['clock']==first['clock']
       and prior['processes']==first['processes'],'source/process/clock changed since review')
  c['runtimeOwner'].preserve(prior['protected'],first['protected'])
  for txid in primary:
   need(prior['nodes'][0]['pool'][txid]==first['nodes'][0]['pool'][txid],'reviewed ordinary signed bytes changed')
  b.newdir(a.out);save(a.out/'before.json',first)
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
    for group in c['workerScope']['fees']:checked(group['plan'])
    c['runtimeOwner'].preserve(after['protected'],before['protected'])
    b.bound(p,before['checkpoint'],before['templateClocks'])
    before['edgeAuthorizations']=authorize(c,p,b,w,k,before,primary,authorizations,included)
    for txid,t in before['selectedTransactions'].items():issued[txid]=t
    c['driver'].disk_guard(b.FLOOR);phase='pacing-native-edge-'+str(index)
    receipt,after=advance_edge(c,p,b,w,before,index,a.out,env,issued);edges.append(receipt)
    for txid in before['selectedTransactions']:included[txid]=len(edges)-1
    save(a.out/f'inclusion-{index:04d}.json',{'edge':receipt,'included':included})
    print(json.dumps({'edge':index,'receipt':receipt,'checkpoint':after['checkpoint'],'includedTransactionIds':before['selectedTransactionOrder']}),flush=True)
    tail=all(i+2<len(edges) for i in included.values())
    ordinary=set(primary)<=set(included)
    if len(edges)>=p['minimumChildren'] and tail and ordinary and after['nodes'][0]['pool']=={}:
     reason='proof_tail_reached';break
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
   final=observe(c,p,b,w,issued,templates=False)
   c['runtimeOwner'].preserve(after['protected'],final['protected'])
   proof,complete=acceptance_proof(c,p,b,first,final,edges,issued,included,authorizations,a.out)
   good=(failure is None and reason=='proof_tail_reached' and len(edges)>=p['minimumChildren']
      and set(primary)<=set(complete) and all(complete.values()) and final['nodes'][0]['pool']=={})
   closing=observe(c,p,b,w,issued,templates=False,queries=p['queriesAfter'] if good else ())
   need(closing['checkpoint']==final['checkpoint'] and closing['clock']==final['clock']
        and closing['processes']==final['processes'],'source/process/clock drift during acceptance proof')
   c['runtimeOwner'].preserve(final['protected'],closing['protected'])
   final=closing
   if final['nodes'][0]['pool']:
    good=False;reason='new_native_pending_after_proof'
   additions=c['runtimeOwner'].preserve(first['protected'],final['protected'])
   need(final['checkpoint']==after['checkpoint'],'unexpected selected head after owned miner hold')
   result=save(a.out/'operation.json',{'schema':'same-claim-native-worker-advance-operation-v1','status':'PASS' if good else 'HELD_INCOMPLETE',
    'helper':ref(Path(__file__).resolve()),'review':review_ref,'plan':plan_ref,'workerScope':p['workerScope'],
    'candidate':c['candidate'],'runtimeContext':p['runtimeContext'],'before':ref(a.out/'before.json'),'after':save(a.out/'after.json',final),
    'selectedChildren':len(edges),'minimumChildren':p['minimumChildren'],'maximumChildren':p['children'],'edges':edges,
    'includedTransactions':included,'transactionProof':proof,'completedRequestedTarget':good,'proofTailComplete':good,
    'stopReason':reason,'failure':failure,'pendingNeedsSeparateReview':sorted(final['nodes'][0]['pool']),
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
