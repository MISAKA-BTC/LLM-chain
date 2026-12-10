#!/opt/homebrew/bin/python3
"""Reviewed bounded normal pacing from an authenticated typed runtime context.
No signing, transaction submission, node restart, DB mutation or clock override.
Execute uses the pinned native miner and pace_to.py for one selected edge at a
time. A transaction operation starts with exact four-peer mempool contents;
empty intervals cannot silently enable native local paid packet construction.
"""
from __future__ import annotations
import argparse, copy, fcntl, hashlib, importlib.util, json, os, re, signal
import subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from pathlib import Path

ROOT=Path('/Users/wata/Downloads/palw-testnet-work')
EV=ROOT/'rdc-same-claim-settlement-20261210'
RECOVERY=EV/'advance_held5565_owner_recovery_locks_v6.py'
RECOVERY_SHA='e3400718bbd59d8cf0b38dca62d9694e739245276979d2b6464f2c352cbdd3a1'
CONTEXT=EV/'restart_same_claim_gc2_v2.py'
CONTEXT_SHA='4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'
F=ROOT/'mac-devnet-short-court-rolling-three';V=F/'variable-clock'
REPO=ROOT/'mac-devnet-2b67d21d6'
LIVE=ROOT/'t12-candidate-88501446/rdc-p2-live-blue3710'
COINBASE='0100000000000000000000000000000000000000'
FLOOR=24719239750
PLAN_KEYS={'schema','purpose','runtimeContext','parent','mode','children',
           'beforeBlue','beforeDaa','stopAtDaa','maxWallSeconds','transactions',
           'addresses','boundsEvidence','queriesBefore','queriesEach','queriesAfter'}

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as stream:return hashlib.file_digest(stream,'sha256').hexdigest()
def load(p):return json.loads(Path(p).read_bytes())
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(item):
 need(set(item)=={'path','sha256'},'exact path+sha256 reference required');p=Path(item['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p,'noncanonical reference')
 need(re.fullmatch('[0-9a-f]{64}',item['sha256']) and sha(p)==item['sha256'],'reference changed: '+str(p));return p
def save(p,value):
 with Path(p).open('x') as out:json.dump(value,out,indent=2,sort_keys=True);out.write('\n');out.flush();os.fsync(out.fileno())
 return ref(p)
def newdir(p):
 need(p.is_absolute() and p.parent.resolve(strict=True)==EV and not p.exists(),'new direct EV child required');p.mkdir(mode=0o700)
def token(p):return p['transactionId']+':'+str(p['index'])
def wire(t):
 value=copy.deepcopy({k:t[k] for k in ('version','inputs','outputs','lockTime','subnetworkId','gas','payload','mass')})
 for row in value['inputs']+value['outputs']:row.pop('verboseData',None)
 return value
def txmap(transactions):
 result={}
 for tx in transactions:
  if tx['subnetworkId']==COINBASE:continue
  txid=tx['verboseData']['transactionId']
  need(re.fullmatch('[0-9a-f]{128}',txid) and txid not in result,'invalid/duplicate native transaction ID')
  result[txid]=wire(tx)
 return result
def template_matches(block,expected):
 txs=block['transactions'];need(sum(t['subnetworkId']==COINBASE for t in txs)==1,'one native coinbase required')
 actual=[wire(t) for t in txs if t['subnetworkId']!=COINBASE]
 pack=lambda x:json.dumps(x,sort_keys=True,separators=(',',':'))
 need(sorted(map(pack,actual))==sorted(map(pack,expected.values())),'native template contains missing or unexpected ordinary transactions')

def validate_plan(p):
 need(set(p)==PLAN_KEYS and p['schema']=='same-claim-current-normal-advance-plan-v1','exact plan schema required')
 need(isinstance(p['purpose'],str) and 1<=len(p['purpose'])<=500,'explicit purpose required')
 need(set(p['parent'])=={'block','blue','daa'} and re.fullmatch('[0-9a-f]{128}',p['parent']['block']),'exact current parent required')
 for name in ('children','beforeBlue','beforeDaa','maxWallSeconds'):
  need(type(p[name]) is int and p[name]>0,'positive integer required: '+name)
 need(all(type(p['parent'][k]) is int and p['parent'][k]>=0 for k in ('blue','daa')),'parent clocks invalid')
 need(p['mode'] in ('transactions','empty') and 1<=p['children']<=4096,'bounded native interval required')
 need(p['parent']['blue']+p['children']<p['beforeBlue'] and p['parent']['daa']<p['beforeDaa'],'budget reaches exclusive boundary')
 need(30<=p['maxWallSeconds']<=7200,'finite operation wall budget required')
 need(p['stopAtDaa'] is None or (p['mode']=='empty' and type(p['stopAtDaa']) is int and p['parent']['daa']<p['stopAtDaa']<p['beforeDaa']),'DAA target must be strictly inside bounds')
 need(isinstance(p['transactions'],list) and len(p['transactions'])<=16,'at most sixteen independent exact transactions')
 if p['mode']=='transactions':need(p['transactions'] and 3<=p['children']<=16 and p['stopAtDaa'] is None,'transaction proof requires 3..16 selected children')
 else:need(p['transactions']==[],'empty interval cannot contain transactions')
 ids=[]
 for t in p['transactions']:
  need(set(t)=={'txid','kind','feeSompi','publicEvidence'} and re.fullmatch('[0-9a-f]{128}',t['txid']),'exact transaction specification')
  need(isinstance(t['kind'],str) and 1<=len(t['kind'])<=40 and type(t['feeSompi']) is int and t['feeSompi']>=0,'transaction kind/fee invalid')
  need(isinstance(t['publicEvidence'],list) and t['publicEvidence'],'quoted/signed public evidence required');ids.append(t['txid'])
 need(len(set(ids))==len(ids),'duplicate transaction intent')
 need(isinstance(p['addresses'],list) and len(set(p['addresses']))==len(p['addresses'])<=64
      and all(isinstance(a,str) and a.startswith('misakadev:') for a in p['addresses']),'exact isolated public addresses required')
 need(not p['transactions'] or p['addresses'],'transaction inputs/outputs need public address coverage')
 need(isinstance(p['boundsEvidence'],list) and p['boundsEvidence'],'native calendar/adoption boundary evidence required')
 names=[]
 for group in ('queriesBefore','queriesEach','queriesAfter'):
  need(isinstance(p[group],list),'read-only native query list required')
  for q in p[group]:
   need(isinstance(q,dict) and isinstance(q.get('name'),str) and q['name'] and
        q.get('method','').startswith('get') and q['method']!='getBlockTemplate','only named read-only native assertions')
   names.append(q['name'])
 need(len(set(names))==len(names),'query names must be unique across phases')
 return p

def bound(plan,head,templates):
 need(len(templates)==4 and len({t['daa'] for t in templates})==1,'four native next clocks differ')
 for t in templates:
  need(t['blue']==head['blue']+1 and t['daa']>=head['daa'],'native next clock is not one forward selected edge')
  need(t['blue']<plan['beforeBlue'] and t['daa']<plan['beforeDaa'],'next native edge reaches an exclusive reviewed boundary')
 return {'targetBlue':plan['parent']['blue']+plan['children'],
         'beforeBlue':min(plan['beforeBlue'],head['blue']+2),'beforeDaa':plan['beforeDaa']}

def module():
 checked({'path':str(RECOVERY),'sha256':RECOVERY_SHA})
 spec=importlib.util.spec_from_file_location('normal_advance_recovery',RECOVERY);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
 return m
def runtime_owner():
 checked({'path':str(CONTEXT),'sha256':CONTEXT_SHA})
 spec=importlib.util.spec_from_file_location('current_normal_runtime_context',CONTEXT)
 owner=importlib.util.module_from_spec(spec);spec.loader.exec_module(owner);return owner
def context(p,m):
 owner=runtime_owner();c=owner.current_context(p['runtimeContext'])
 for item in p['boundsEvidence']+[item for t in p['transactions'] for item in t['publicEvidence']]:checked(item)
 c.update(runtimeOwner=owner,operation=load(checked(c['initialOwnerRecovery'])),held=c['observed'])
 return c

def points_for(txs):
 inputs=[token(i['previousOutpoint']) for t in txs.values() for i in t['inputs']]
 need(len(set(inputs))==len(inputs),'transaction set has overlapping/dependent funding inputs')
 outputs=[txid+':'+str(n) for txid,t in txs.items() for n in range(len(t['outputs']))]
 need(not set(inputs)&set(outputs),'dependent transaction batch needs separate serialized review')
 return sorted(inputs+outputs)
def observe(c,p,*,pool_ids,template_ids=None,txs=None,full=False,queries=()):
 m,x,common,audit=c['m'],c['x'],c['common'],c['audit']
 m.absent(V/'heartbeat-permit.json');m.absent(V/'floor-parent')
 processes=c['runtimeOwner'].process_set(c)
 top=load(checked(c['topology']))
 address=next(v.split('=',1)[1] for v in top['node'][0]['argv'] if v.startswith('--palw-heartbeat-miner-address='))
 def one(n):
  with closing(audit.WsRpc(port=38119+n,timeout=90)) as peer:
   before=audit.request(peer,'getBlockDagInfo');info=audit.request(peer,'getInfo');status=audit.request(peer,'getPalwNodeStatus')
   need(info['isSynced'] and status['pruningImportStable'] and status['importSessionAvailable'] and
        status['importSessionPhase'] in ('idle','legacy-stable'),'native freshness/import readiness lost')
   identity=[status[k] for k in ('genesisHash','consensusParamsId','consensusScheduleId')]
   need(identity==[c['held']['checkpoint'][k] for k in ('genesis','params','schedule')],'native network identity changed')
   peers=audit.request(peer,'getConnectedPeerInfo')['peerInfo']
   need(peers and all(row['address']['ip']=='127.0.0.1' and not row['is_ibd_peer'] for row in peers),'external/disconnected/IBD peer')
   entries=audit.request(peer,'getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})['mempoolEntries']
   need(all(e['transaction']['subnetworkId']!=COINBASE for e in entries),'coinbase in mempool')
   pool=txmap([e['transaction'] for e in entries]);need(set(pool)==set(pool_ids),'mempool contains missing, unexpected or orphan transaction')
   expected=pool if txs is None else txs
   need(all(pool[k]==expected[k] for k in pool),'native pending transaction bytes changed')
   profile=audit.request(peer,'getPalwFenceSchedule',{'view':'isolated-gc2-profile-v1','key':''})
   need(profile['available'] and profile['found'],'native profile unavailable')
   profile=json.loads(profile['viewJson']);need(profile==c['held']['nodes'][n-1]['profile'],'profile adoption requires a separate reviewed context')
   body=audit.request(peer,'getBlock',{'hash':before['sink'],'includeTransactions':True})['block']
   need(body['header']['hash']==before['sink'] and body['verboseData']['isChainBlock'] and not body['verboseData']['isHeaderOnly'],'selected body unavailable')
   h=body['header'];head={'block':h['hash'],'parent':body['verboseData']['selectedParentHash'],'blue':h['blueScore'],'daa':h['daaScore'],
     'palwCommitment':h['palwStateRoot'],'utxoCommitment':h['utxoCommitment'],'genesis':identity[0],'params':identity[1],'schedule':identity[2]}
   source=audit.request(peer,'getBlock',{'hash':c['switch'].HOLD,'includeTransactions':False})['block']
   need(source['verboseData']['isChainBlock'],'original rejected-carrier source left the selected chain')
   query=list(p['queriesEach'])+list(queries)
   snap=common.snapshot(peer,before['sink'],query) if full else None
   values=snap['observations'] if full else {q['name']:common.observation(peer,q,head) for q in query}
   collector=c.get('gc2ObservationPoints')
   need(collector is None or callable(collector),'GC2 observation collector must be an internal scoped function')
   wanted=points_for(expected) if collector is None else collector(expected)
   reads=audit.request(peer,'getPalwAcceptanceReads',{'reserveBlocks':[],'outpoints':wanted}) if wanted else None
   public=[]
   if reads:
    need(reads['available'] and reads['sink']==before['sink'] and reads['virtualDaa']==before['virtualDaaScore'] and
         reads['reserveBalances']==[] and sorted(v['outpoint'] for v in reads['outpoints'])==wanted,'native UTXO read context differs')
    coins=audit.request(peer,'getUtxosByAddresses',{'addresses':p['addresses']})['entries']
    public=sorted([v for v in coins if token(v['outpoint']) in wanted],key=lambda v:token(v['outpoint']))
    need(len({token(v['outpoint']) for v in public})==len(public),'duplicate public UTXO address rows')
   template=None
   if template_ids is not None:
    template=audit.request(peer,'getBlockTemplate',{'payAddress':address,'extraData':[]})
    need(template['isSynced'] and before['sink'] in template['block']['header']['parentsByLevel'][0],'native next template lost current parent')
    template_matches(template['block'],{k:expected[k] for k in template_ids})
   need(audit.request(peer,'getBlockDagInfo')==before,'selected parent drift during observation')
   return {'node':n,'peerId':info['p2pId'],'checkpoint':head,'virtualDaa':before['virtualDaaScore'],'profile':profile,
      'pool':pool,'transactions':expected,'snapshot':snap,'observations':values,'backing':reads,'publicUtxos':public,
      'body':{'header':h,'parent':head['parent'],'transactions':[{'id':t['verboseData']['transactionId'],'transaction':wire(t)} for t in body['transactions']]},
      'template':template}
 with ThreadPoolExecutor(max_workers=4) as pool:rows=list(pool.map(one,range(1,5)))
 need(len({r['peerId'] for r in rows})==4,'four distinct native peers required')
 for key in ('checkpoint','virtualDaa','profile','pool','transactions','snapshot','observations','backing','publicUtxos','body'):
  need(all(r[key]==rows[0][key] for r in rows),'four-node mismatch: '+key)
 clock=load(V/'clock.json')
 need(clock['version']==1 and clock['genesis']==rows[0]['checkpoint']['genesis'] and ref(V/'origin.json')==c['held']['origin'],'clock identity/origin changed')
 need(c['runtimeOwner'].process_set(c)==processes,'process changed during observation')
 clocks=[{'blue':r['template']['block']['header']['blueScore'],'daa':r['template']['block']['header']['daaScore']} for r in rows] if template_ids is not None else []
 if clocks:need(all(t['daa']==r['virtualDaa'] for t,r in zip(clocks,rows,strict=True)),'native permit DAA differs from actual next template')
 return {'checkpoint':rows[0]['checkpoint'],'nodes':rows,'templateClocks':clocks,
    'clock':clock,'clockSha256':sha(V/'clock.json'),'origin':ref(V/'origin.json'),'processes':processes,
    'protected':c['runtimeOwner'].protected(c) if full else None,'permitAbsent':True}

def public_coin(read,rows):
 match=[x for x in rows if token(x['outpoint'])==read['outpoint']]
 need(len(match)==1,'public addresses do not cover an exact present transaction coin')
 row=match[0];u=row['utxoEntry']
 need(u['amount']==read['amount'] and u['scriptPublicKey']==f"{read['scriptVersion']:04x}"+read['scriptHex']
      and u['blockDaaScore']==read['blockDaaScore'] and u['isCoinbase']==read['isCoinbase'],'public/native UTXO rows differ')
 return row
def validate_funding(p,before):
 txs=before['nodes'][0]['transactions'];row=before['nodes'][0]
 reads={r['outpoint']:r for r in row['backing']['outpoints']} if row['backing'] else {}
 for intent in p['transactions']:
  tx=txs[intent['txid']];total=0
  for i in tx['inputs']:
   r=reads[token(i['previousOutpoint'])];need(r['present'],'reviewed ordinary funding input is absent')
   public_coin(r,row['publicUtxos']);total+=r['amount']
  need(total-sum(v['value'] for v in tx['outputs'])==intent['feeSompi'],'actual native transaction fee differs from reviewed intent')
  for i in range(len(tx['outputs'])):need(not reads[intent['txid']+':'+str(i)]['present'],'expected transaction was already accepted')
 return txs
def body_matches(observed,expected):
 txs={t['id']:t['transaction'] for t in observed['nodes'][0]['body']['transactions'] if t['transaction']['subnetworkId']!=COINBASE}
 need(txs==expected,'actual selected body differs from the exact reviewed transaction set')
def stable(observed):
 result=copy.deepcopy(observed)
 for row in result['nodes']:row.pop('template',None)
 return result

def run_edge(c,p,before,txs,index,out,env):
 m=c['m'];directory=out/f'edge-{index:04d}';directory.mkdir(mode=0o700)
 bounds=bound(p,before['checkpoint'],before['templateClocks'])
 save(directory/'before.json',before);m.save_bytes(directory/'clock-before.json',(V/'clock.json').read_bytes())
 save(directory/'nonce-before.json',c['common'].inventory(V/'nonce'))
 controller=c['runtimeOwner'].paced_controller(c);checked(controller['controller'])
 command=[sys.executable,'-B',controller['controller']['path'],*controller['arguments'],
          '--blocks','1','--before-blue',str(bounds['beforeBlue'])]
 expected=txs if index==1 else {}
 if expected:command+=['--require-transaction',sorted(expected)[0]]
 save(directory/'intent.json',{'command':command,'parent':before['checkpoint'],'nativeNext':before['templateClocks'],
     'expectedBodyIds':sorted(expected),'bounds':bounds,'clockWriter':controller['controller'],'originalClockAlgorithm':str(F/'pace_to.py')})
 child=None;permit=None
 try:
  with (directory/'pacer.log').open('xb') as log:
   child=subprocess.Popen(command,cwd=REPO,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
  code=child.wait(timeout=320)
 finally:
  try:m.stop_owned(child,'owned one-edge normal pacer')
  finally:
   permit=m.park_permit(directory,'paced')
   save(directory/'pacer-result.json',{'pid':None if child is None else child.pid,'returncode':None if child is None else child.returncode,'permit':permit})
 need(code==0,'native pacer failed; no automatic retry')
 expected_permit={'sink':before['checkpoint']['block'],'daa':before['nodes'][0]['virtualDaa']}
 if expected:expected_permit['transactionId']=sorted(expected)[0]
 need(permit is not None and permit['value']==expected_permit,'normal pacer permit differs from exact checked parent/transaction')
 after=observe(c,p,pool_ids=[],txs=txs)
 need(after['checkpoint']['parent']==before['checkpoint']['block'] and after['checkpoint']['blue']==before['checkpoint']['blue']+1,'pacer produced other than one selected edge')
 need(after['checkpoint']['daa']==before['templateClocks'][0]['daa'] and after['checkpoint']['daa']<p['beforeDaa'],'actual selected DAA differs from reviewed native template')
 need(after['clock']['timestampMs']>=before['clock']['timestampMs'],'normal clock moved backwards')
 body_matches(after,expected)
 m.save_bytes(directory/'clock-after.json',(V/'clock.json').read_bytes());save(directory/'nonce-after.json',c['common'].inventory(V/'nonce'))
 receipt=save(directory/'result.json',{'status':'PASS','before':ref(directory/'before.json'),'after':save(directory/'after.json',after),
   'permit':permit,'pacerLog':ref(directory/'pacer.log'),'actualTransactionIds':sorted(expected),'helperClockWrites':0,'headerOrDaaOverrides':0})
 return receipt,after

def prove_transactions(c,p,first,final,edges,out):
 txs=first['nodes'][0]['transactions']
 if not txs:return None
 chain=[load(checked(load(checked(r))['after']))['checkpoint']['block'] for r in edges]
 need(len(chain)>=3,'inclusion, accepting child and proof child required')
 reports=[]
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   dag=c['audit'].request(peer,'getBlockDagInfo');need(dag['sink']==final['checkpoint']['block'],'proof head drift')
   history=c['audit'].request(peer,'getVirtualChainFromBlock',{'startHash':p['parent']['block'],'includeAcceptedTransactionIds':True})
   need(not history['removedChainBlockHashes'] and history['addedChainBlockHashes']==chain,'selected history differs from actual paced edges')
   accepted={}
   for txid in txs:
    groups=[g['acceptingBlockHash'] for g in history['acceptedTransactionIds'] if txid in g['acceptedTransactionIds']]
    need(groups==[chain[1]],'ordinary transaction was not accepted exactly once by its selected child')
    accepted[txid]=groups[0]
   need(c['audit'].request(peer,'getBlockDagInfo')==dag,'head changed during acceptance proof')
   reports.append({'node':n,'history':history,'accepted':accepted})
 need(all(r['history']==reports[0]['history'] for r in reports),'four-node acceptance history differs')
 row=final['nodes'][0];reads={r['outpoint']:r for r in row['backing']['outpoints']};coins=[]
 for txid,t in txs.items():
  for i in t['inputs']:need(not reads[token(i['previousOutpoint'])]['present'],'accepted input is still unspent')
  for index,v in enumerate(t['outputs']):
   r=reads[txid+':'+str(index)]
   need(r['present'] and not r['isCoinbase'] and r['amount']==v['value'] and
        f"{r['scriptVersion']:04x}"+r['scriptHex']==v['scriptPublicKey'],'accepted native output amount/script differs')
   coins.append(public_coin(r,row['publicUtxos']))
 return save(out/'transaction-proof.json',{'status':'PASS','inclusionBlock':chain[0],'acceptingBlock':chain[1],
   'proofChild':chain[2],'selectedFollowingInclusion':len(chain)-1,'actualFees':{t['txid']:t['feeSompi'] for t in p['transactions']},
   'fourNodeAcceptance':reports,'beforeBacking':first['nodes'][0]['backing'],'afterBacking':row['backing'],
   'spentPublicCoins':first['nodes'][0]['publicUtxos'],'newPublicCoins':coins,'selectedCheckpoint':final['checkpoint'],
   'domainStatus':'NOT_INFERRED: use the separately supplied native query assertions and same-Claim settlement oracle'})

def native_permit_rule(c):
 source=ROOT/'rdc-integration-20261209';relative='kaspad/src/palw_heartbeat_miner.rs'
 commit=c['candidateValue']['commit']
 raw=subprocess.check_output(['git','show',commit+':'+relative],cwd=source)
 text=raw.decode();start=text.index('let allow_local_packet = match permit {')
 end=text.index('let local_candidate = if allow_local_packet',start);rule=text[start:end]
 need('Some(permit) if permit.require_local_paid_packet' in rule and 'Some(_) => false' in rule
      and 'permit.transaction_id.is_some()' in rule,'native ordinary permit no longer excludes local paid packets')
 return {'source':{'repository':str(source),'commit':commit,'path':relative,'sha256':hashlib.sha256(raw).hexdigest()},
         'ordinaryHistoricalPermitAllowsLocalPaidPacket':False,
         'transactionHistoricalPermitAllowsLocalPaidPacket':False,'helperUsesRequireLocalPaidPacket':False}

def pure_tests():
 p={'schema':'same-claim-current-normal-advance-plan-v1','purpose':'synthetic guard check','runtimeContext':{},
    'parent':{'block':'a'*128,'blue':10,'daa':5},'mode':'empty','children':4,'beforeBlue':20,'beforeDaa':9,
    'stopAtDaa':None,'maxWallSeconds':120,'transactions':[],'addresses':[],'boundsEvidence':[{}],
    'queriesBefore':[],'queriesEach':[],'queriesAfter':[]}
 validate_plan(p);bound(p,p['parent'],[{'blue':11,'daa':5}]*4)
 for clocks in ([{'blue':12,'daa':5}]*4,[{'blue':11,'daa':9}]*4,[{'blue':11,'daa':4}]*4,
                [{'blue':11,'daa':5}]*3,[{'blue':11,'daa':5}]*3+[{'blue':11,'daa':6}]):
  try:bound(p,p['parent'],clocks)
  except RuntimeError:pass
  else:raise AssertionError('unsafe native bound accepted')
 for key,value in [('children',4097),('children',10),('stopAtDaa',9),('maxWallSeconds',999999),('mode','local-paid-packet'),('transactions',[{}])]:
  bad=copy.deepcopy(p);bad[key]=value
  try:validate_plan(bad)
  except (RuntimeError,KeyError):pass
  else:raise AssertionError('unbounded/unknown plan accepted')
 tx={'version':1,'inputs':[{'previousOutpoint':{'transactionId':'b'*128,'index':0},'signatureScript':'aa','sequence':0,'sigOpCount':1}],
     'outputs':[{'value':7,'scriptPublicKey':'0000aa'}],'lockTime':0,'subnetworkId':'00'*20,'gas':0,'payload':'','mass':1}
 cb=copy.deepcopy(tx);cb['subnetworkId']=COINBASE
 template_matches({'transactions':[cb,tx]},{'c'*128:tx})
 for actual in ([cb],[cb,tx,tx],[tx]):
  try:template_matches({'transactions':actual},{'c'*128:tx})
  except RuntimeError:pass
  else:raise AssertionError('unexpected/missing native body accepted')
 try:points_for({'c'*128:tx,'d'*128:tx})
 except RuntimeError:pass
 else:raise AssertionError('double-spend transaction set accepted')

def main():
 parser=argparse.ArgumentParser(description=__doc__)
 parser.add_argument('mode',choices=('self-test','audit','review','execute'))
 parser.add_argument('--plan',type=Path);parser.add_argument('--plan-sha256')
 parser.add_argument('--review',type=Path);parser.add_argument('--review-sha256')
 parser.add_argument('--out',type=Path)
 a=parser.parse_args();os.umask(0o077)
 need(__debug__ and sys.version_info>=(3,11) and sys.platform=='darwin','unoptimized Python3.11+ on authorized Mac required')
 pure_tests()
 if a.mode=='self-test':print(json.dumps({'status':'PASS','guardTests':'PASS','runtimeOperations':0}));return
 m=module();static=m.static_inputs();need(a.out is not None,'new evidence output required')
 if a.mode=='audit':
  newdir(a.out);r=save(a.out/'audit.json',{'status':'PREPARATION_ONLY','helper':ref(Path(__file__).resolve()),'recoveryHelper':ref(RECOVERY),
   'staticInputs':static,'guardTests':'PASS','runtimeOperations':0,'candidateReview':'NOT_RUN','nativeQuotes':'NOT_RUN',
   'ordinaryController':str(F/'pace_to.py'),'maxSelectedChildren':4096,'maxTransactionChildren':16,
   'strictBeforeBlueAndDaa':True,'localPaidPackets':False,'operationReceipt':'NOT_RUN'})
  print(json.dumps({'prepared':r,'runtimeOperations':0}));return
 need(a.plan is not None and a.plan_sha256 is not None,'exact reviewed normal advance plan required')
 plan_ref={'path':str(a.plan),'sha256':a.plan_sha256};p=validate_plan(load(checked(plan_ref)))
 c=context(p,m);permit_rule=native_permit_rule(c);ids=[t['txid'] for t in p['transactions']]
 with ExitStack() as stack:
  for path in (REPO/'target/.palw-native-validation.lock',LIVE/'r13-operations/fleet.lock'):
   handle=stack.enter_context(path.open('r'));fcntl.flock(handle,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(FLOOR);c['driver'].scan_operators(c['recovery'])
  first=observe(c,p,pool_ids=ids,template_ids=ids,full=True,queries=p['queriesBefore'])
  c['runtimeOwner'].preserve(c['protectedTrees'],first['protected'])
  need({k:first['checkpoint'][k] for k in ('block','blue','daa')}==p['parent'],'actual selected parent differs from plan')
  body_matches(first,{}) # No already-included unreviewed parent carrier may be accepted incidentally.
  txs=validate_funding(p,first);bound(p,first['checkpoint'],first['templateClocks'])
  if a.mode=='review':
   newdir(a.out)
   value={'schema':'same-claim-current-normal-advance-review-v1','helper':ref(Path(__file__).resolve()),'plan':plan_ref,
       'candidate':c['candidate'],'runtimeContext':p['runtimeContext'],'before':save(a.out/'before.json',first),
       'nativePermitRule':permit_rule,'staticInputs':static,'signatures':0,'submissions':0,'runtimeOperations':0,
       'description':'exact current parent, bounded normal one-edge permits, four-node selected receipts'}
   r=save(a.out/'review.json',value);print(json.dumps({'reviewed':r,'runtimeOperations':0}));return
  need(a.review is not None and a.review_sha256 is not None,'exact previous review required')
  review_ref={'path':str(a.review),'sha256':a.review_sha256};review=load(checked(review_ref))
  need(review['schema']=='same-claim-current-normal-advance-review-v1' and review['helper']==ref(Path(__file__).resolve()) and
       review['plan']==plan_ref and review['candidate']==c['candidate'] and review['nativePermitRule']==permit_rule,'review does not bind this operation')
  need(stable(first)==stable(load(checked(review['before']))),'selected state, mempool, clock or files changed since review')
  newdir(a.out);save(a.out/'before.json',first)
  save(a.out/'intent.json',{'review':review_ref,'plan':plan_ref,'candidate':c['candidate'],
    'startingParent':p['parent'],'maxChildren':p['children'],'beforeBlue':p['beforeBlue'],'beforeDaa':p['beforeDaa']})
  c['common'].install_interrupt_cleanup()
  miner=None;edges=[];phase='prepared';after=first;reason='child_budget_completed';start=time.monotonic()
  try:
   m.static_inputs();c['driver'].scan_operators(c['recovery']);env=c['runtimeOwner'].runtime_env(c)
   command=[sys.executable,'-Bu',str(V/'metal_devnet.py')]
   save(a.out/'miner-intent.json',{'command':command,'cwd':str(REPO),'environment':env,'nativePermitRule':permit_rule})
   with (a.out/'miner.log').open('xb') as log:
    miner=subprocess.Popen(command,cwd=REPO,env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
   save(a.out/'miner-started.json',{'pid':miner.pid,'command':command})
   for index in range(1,p['children']+1):
    phase='normal-edge-'+str(index);need(miner.poll() is None,'owned native miner exited')
    if time.monotonic()-start>=p['maxWallSeconds']:
     need(p['mode']=='empty','transaction proof wall budget exhausted');reason='wall_budget_hold';break
    if index>1:
     before=observe(c,p,pool_ids=[],template_ids=[],txs=txs)
     try:bound(p,before['checkpoint'],before['templateClocks'])
     except RuntimeError as e:
      # Only the known forward exclusive bound may produce a successful empty hold.
      if p['mode']!='empty' or 'exclusive reviewed boundary' not in str(e):raise
      save(a.out/'boundary-hold.json',{'reason':str(e),'observed':before});after=before;reason='native_boundary_hold';break
    else:before=first
    c['driver'].disk_guard(FLOOR)
    receipt,after=run_edge(c,p,before,txs,index,a.out,env);edges.append(receipt)
    print(json.dumps({'phase':phase,'receipt':receipt,'checkpoint':after['checkpoint'],'permitAbsent':True}),flush=True)
    if p['stopAtDaa'] is not None and after['checkpoint']['daa']>=p['stopAtDaa']:
     reason='target_daa_reached';break
   phase='holding'
   extra=m.park_permit(a.out,'final');exit_=m.stop_owned(miner,'owned native miner')
   save(a.out/'miner-result.json',{'pid':miner.pid,'returncode':exit_,'extraPermit':extra,'log':ref(a.out/'miner.log')})
   c['driver'].scan_operators(c['recovery'])
   completed=(p['stopAtDaa'] is not None and after['checkpoint']['daa']>=p['stopAtDaa']) or (p['stopAtDaa'] is None and len(edges)==p['children'])
   final=observe(c,p,pool_ids=[],txs=txs,full=True,queries=p['queriesAfter'] if completed else [])
   need(final['checkpoint']==after['checkpoint'],'selected head drift after holding')
   additions=c['runtimeOwner'].preserve(first['protected'],final['protected'])
   need(final['clock']['timestampMs']>=first['clock']['timestampMs'],'normal clock moved backwards')
   phase='native-selected-proof';proof=prove_transactions(c,p,first,final,edges,a.out)
   last=observe(c,p,pool_ids=[],txs=txs,full=True,queries=p['queriesAfter'] if completed else [])
   need(stable(last)==stable(final),'selected state changed during final proof')
   receipt=save(a.out/'operation.json',{'schema':'same-claim-current-normal-advance-operation-v1','status':'PASS',
    'helper':ref(Path(__file__).resolve()),'review':review_ref,'plan':plan_ref,'candidate':c['candidate'],
    'runtimeContext':p['runtimeContext'],'before':ref(a.out/'before.json'),'after':save(a.out/'after.json',last),
    'selectedChildren':len(edges),'requestedChildren':p['children'],'edges':edges,'transactionProof':proof,
    'stopReason':reason,'completedRequestedTarget':completed,'afterAssertions':'PASS' if completed else 'NOT_RUN_TARGET_NOT_REACHED',
    'newJournalRecords':additions,'permitAbsent':True,'floorParentAbsent':True,'clockWriter':c['runtimeOwner'].paced_controller(c)['controller'],
    'nativePermitRule':permit_rule,'helperClockWrites':0,'headerOrDaaOverrides':0,'helperSignatures':0,
    'helperTransactionSubmissions':0,'profileChanges':0,'actualSettlement':'NOT_INFERRED','publicDeployment':'NOT_RUN'})
   print(json.dumps({'completed':receipt,'checkpoint':last['checkpoint'],'completedRequestedTarget':completed,'stopReason':reason}),flush=True)
  except BaseException as error:
   cleanup=[]
   try:cleanup.append({'parkedPermit':m.park_permit(a.out,'failure')})
   except BaseException as e:cleanup.append({'permitError':str(e)})
   try:cleanup.append({'minerExit':m.stop_owned(miner,'owned native miner')})
   except BaseException as e:cleanup.append({'minerStopError':str(e)})
   try:
    observed={str(port):c['common'].dag(port) for port in range(38120,38124)}
    cleanup.append({'actualDagInfo':save(a.out/'failure-dag-info.json',observed)})
   except BaseException as e:cleanup.append({'readOnlyObservationError':str(e)})
   save(a.out/'failure.json',{'phase':phase,'errorType':type(error).__name__,'error':str(error),'completedEdges':edges,
        'cleanup':cleanup,'automaticRetry':False,'automaticRollback':False,'clockOrDatabaseRestore':False})
   raise

if __name__=='__main__':main()
