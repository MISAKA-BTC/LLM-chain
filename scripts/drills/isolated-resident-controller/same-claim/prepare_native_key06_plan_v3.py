#!/opt/homebrew/bin/python3
"""Root-invoked read-only capture of four submitted KEY06 carriers and a finite plan.
No key reads, signatures, submissions, blocks, clock writes, or process control.
Exact native mempool bytes and quoted fees are inputs, never mining authority.
"""
from __future__ import annotations
import argparse,copy,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
PINS={
 'same_claim_cohorts.py':'3321ecb02222e04fba01e69d17ff8b9d29da918c12ee18721e7d78bad856f333',
 'same_claim_orchestrator.py':'b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8',
 'same_claim_role_preparation.py':'8671d49875265adac27655d8688861a2a4b84a4fe5ba4cc61976c94b98ebc6fe',
 'native_worker_wire.py':'034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d',
 'prepare_native_worker_scope_future_v5.py':'fb728138c3d5d8c6042dbaf5677bcc080fda8aa876b040559b267d3016077b9b',
 'advance_same_claim_workers_future_v7.py':'ed595b6a0e4d9b45515bd7f1b7fa020c68fddbe7356a45c6df974089160a7b4f',
 'native_key06_primary_authority_v2.py':'e95a9c3ad59e84dafa1769cbff444c1d66eaa662b770cedea2da8187783502fd'}
TAIL_PRODUCERS={
 'prepare_key06_tail_funding_v1.py':'e19c3a7f04dd422f52601d29fb3d908368cec030a01f2da2e611bfa674c5e809',
 'prepare_key06_tail_funding_v2.py':'eabae2548d34078407ca1a9eb8cd9bf97f7cb5d60029907114435729d54a24c1'}
NATIVE={'consensus/core/src/palw_tb1/common_keys.rs': '16ff09e607245607f4a6c1b388c3a14fd09ce22254dab6deca04c79cad3e5ddb', 'consensus/core/src/palw_tb1/split_contract/default_schedule.rs': 'd85accd7f8d798ad829cd6fc3c81424fab9f902b68fa7b757fb2d78b13797368', 'misaka/apps/cli/src/paid_hex64.rs': '854dad696e1d607d723c6d694b57834cc8c0fee7bf597d9be9cd42b21b44e134', 'misaka/apps/cli/src/paid_submission.rs': '5f507daa19facc62cae4f43182644cbf0e00e434ec233d73bee2873af8562941', 'consensus/src/consensus/mod.rs': '4816399bb2013e1cc5058eb8ebbe18f5f8ad2ade114157d3cb20bf0bea3e91bd', 'consensus/src/pipeline/virtual_processor/private_tb1_close.rs': '0eb427a07ae0ea0f632d04436710fafc839bc53d64e5a42ac04aca913a9d8c84', 'rpc/service/src/service.rs': 'cbb20f0846f018cd757b85d3a88424da45061b8f0037d1238a601e45b05448c1'}
BODY=3045;PROPOSAL=472;PAYLOAD=34436

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact immutable reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical reference')
 return p
def pairs(rows):
 d={}
 for k,v in rows:need(k not in d,'duplicate JSON field');d[k]=v
 return d
def read(p):
 p=Path(p);need(p.is_file() and not p.is_symlink() and p.stat().st_size<=16<<20,'bounded public file required')
 return json.loads(p.read_bytes(),object_pairs_hook=pairs,parse_constant=lambda _:need(False,'nonfinite JSON'))
def save(p,v):
 with p.open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module(name,label):
 p=checked({'path':str(E/name),'sha256':PINS[name]});spec=importlib.util.spec_from_file_location(label,p)
 m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def output(result):
 need(result['state']=='completed' and result['exit']==0 and result['privateBytesRecorded'] is False
      and result['selectedAcceptanceVerified'] is False,'successful actual command receipt required')
 try:return json.loads(result['stdout'],object_pairs_hook=pairs)
 except json.JSONDecodeError:raise RuntimeError('native KEY06 command did not retain its exact JSON output')
def point(v):return v['transactionId']+':'+str(v['index'])
def command_receipts(ctx,commands,document,head):
 need(document['context']==ref(ctx.path) and len(document['commands'])==12,'exact original12-command KEY06 manifest required')
 refs=[];results=[]
 for i,c in enumerate(document['commands']):
  seat=i//2 if i<8 else i-8;role=('proof' if i%2==0 else 'owner') if i<8 else 'submit'
  op={'proof':'prove-tb1-keys','owner':'bind-tb1-keys','submit':'submit-paid-hex64'}[role]
  base=ctx.argv(c['node']);args=c['argv'][len(base):]
  need(c['name']==f'key06-{role}-{seat}' and c['background'] is False and c['argv'][:len(base)]==base
       and args[:2]==['mining',op] and 'stdinSeedFile' not in c,'unexpected KEY06 command')
  need(c['parent']==(head['block'] if i<8 else None),'KEY06 command parent differs')
  path=ctx.root/'command-results'/(sha(commands)+f'-{i:02d}.json');r=read(checked(ref(path)))
  intent=read(checked(r['intent']))
  need(intent['kind']=='mutation-intent' and intent['command']==ref(commands) and intent['index']==i
       and intent['argv']==c['argv'] and intent['node']==c['node'] and intent['expectedParent']==c['parent']
       and intent['output']==c.get('output') and intent['stdinSeedPath'] is None,'command intent does not bind actual execution')
  if i<8:need(r['output']==ref(Path(c['output'])),'native proof/binding output changed after execution')
  refs.append(ref(path));results.append(output(r))
 return refs,results

def main():
 p=argparse.ArgumentParser(description=__doc__)
 for name in ('cohort-config','commands','funding','worker-scope','out'):p.add_argument('--'+name,type=Path,required=True)
 for name in ('commands','funding','worker-scope'):p.add_argument('--'+name+'-sha256',required=True)
 p.add_argument('--maximum-children',type=int,default=16);p.add_argument('--max-wall-seconds',type=int,default=1800)
 a=p.parse_args();os.umask(0o077);need(__debug__ and sys.platform=='darwin','unoptimized authorized Mac required')
 sys.path.insert(0,str(E));helpers=[{'path':str(E/n),'sha256':s} for n,s in PINS.items()]
 for item in helpers:checked(item)
 cohort=module('same_claim_cohorts.py','key06_plan_cohort');wire=module('native_worker_wire.py','key06_plan_wire')
 ctx=cohort.CohortContext(a.cohort_config)
 command_ref={'path':str(a.commands),'sha256':a.commands_sha256};commands=checked(command_ref);document=read(commands)
 funding_ref={'path':str(a.funding),'sha256':a.funding_sha256};funding=read(checked(funding_ref))
 scope_ref={'path':str(a.worker_scope),'sha256':a.worker_scope_sha256};scope=read(checked(scope_ref))
 need(scope['schema']=='same-claim-native-worker-future-scope-v1' and scope['status']=='PREPARED_NOT_ADVANCED'
      and scope['helper']=={'path':str(E/'prepare_native_worker_scope_future_v5.py'),'sha256':PINS['prepare_native_worker_scope_future_v5.py']}
      and scope['cohortConfig']==ref(ctx.path) and scope['runtimeContext']==ctx.c['runtimeContext']
      and scope['allowedLocalPaidPackets'] is False,'actual same-context future worker scope required')
 checked(scope['runtimeContext']);checked(scope['sourceEvidence']);candidate=read(checked(scope['candidate']))
 need(candidate['commit']=='a614342e3e1f9f6b894407ab6ae8c76de5f4040a','unreviewed native candidate')
 manifest=read(checked(candidate['manifest']))
 need(all(manifest[k]==v for k,v in NATIVE.items()),'KEY06 native source does not match fixed candidate')
 need(funding['schema']=='same-claim-native-key06-tail-funding-v1' and funding['genesis']==ctx.genesis,
      'actual four separately allocated KEY06 tail grants required')
 fund_review=read(checked(funding['sourceEvidence']));ledger=read(checked(funding['localAllocationLedger']))
 producer=fund_review['helper'];producer_path=checked(producer);producer_name=producer_path.name
 need(producer_name in TAIL_PRODUCERS and producer=={'path':str(E/producer_name),'sha256':TAIL_PRODUCERS[producer_name]}
      and fund_review['cohortConfig']==ref(ctx.path) and fund_review['candidate']==scope['candidate'],
      'KEY06 funding review source differs')
 head=scope['source'];cal=scope['calendar'];selected=cal.get('selectedSuccessor')
 need(selected is not None and funding['assignment']==selected['assignment'] and funding['generation']==cal['epoch']+1
      and fund_review['source']==head and fund_review['selectedSuccessor']==selected,'original unsigned successor source changed')
 need(ledger['schema']=='same-claim-key06-local-allocation-v1' and ledger['review']==funding['sourceEvidence']
      and ledger['assignment']==funding['assignment'],'separate KEY06 allocation ledger differs')
 directory=ctx.root/'cohorts'/funding['assignment']
 need(commands==directory/'key06.commands.json','KEY06 manifest outside actual successor directory')
 prep_ref=ref(directory/'review.json');prep=read(checked(prep_ref))
 need(prep['source']==head and prep['calendar']==cal and prep['selection']==selected and prep['funding']==funding_ref,
      'retained owner preparation differs from same-parent funding/scope')
 need(3<=a.maximum_children<=16 and head['blue']+a.maximum_children<scope['beforeBlue']
      and head['daa']<scope['beforeDaa'] and 30<=a.max_wall_seconds<=7200,'finite native proof budget reaches its boundary')
 need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==E and not a.out.exists(),'new direct EV evidence directory required')
 receipts,results=command_receipts(ctx,commands,document,head);expected={};grants={};public=[];addresses=set()
 need(len(funding['seats'])==4 and [x['seat'] for x in funding['seats']]==[0,1,2,3],'exact ordered four seats required')
 for seat,item in enumerate(funding['seats']):
  coin=item['funding']['coin'];grant=item['funding'];quote=fund_review['quotes'][seat]['fourPeers'][0]['bindingFunding']
  proof,binding,submission=results[2*seat],results[2*seat+1],results[8+seat]
  need(proof['pinnedBlock']==head['block'] and proof['assignment']==funding['assignment'] and proof['seat']==seat,
       'possession proof differs from actual successor')
  need(binding['assignment']==funding['assignment'] and binding['seat']==seat and binding['point']==head['parent']
       and binding['fundingOutpoint']==coin['outpoint'] and binding['feeSompi']==quote['feeSompi'],
       'owner signed result differs from unsigned terms/input/fee')
  packet_ref=ref(directory/f'seat-{seat}-key06-paid.json');packet=read(checked(packet_ref))
  need(set(packet)<={'genesis','pinned_block','source_parent','transactions','common_panel_close','g14_approval','public_final'}
       and packet['genesis']==ctx.genesis and packet['pinned_block']==head['block'] and packet['source_parent']==head['parent']
       and all(packet.get(k) is None for k in ('common_panel_close','g14_approval','public_final'))
       and len(packet['transactions'])==len(binding['transactions'])==1,'single native KEY06 SignedStage required')
  txid=binding['transactionId'];wire.hexbytes(txid,64);tx=copy.deepcopy(packet['transactions'][0]);tx['id']=txid;tx=wire.core(tx);wire.encode(tx)
  signed=copy.deepcopy(binding['transactions'][0]);signed['id']=txid
  need(wire.core(signed)==tx and submission=={'transactionIds':[txid]},'submitted packet/result ID does not match exact owner-signed bytes')
  payload=wire.hexbytes(tx['payload']);elected=selected['seats'][seat]
  need(len(payload)==PAYLOAD and payload[:8]==b'TB1KEY06' and payload[8:72].hex()==ctx.genesis
       and payload[72:136].hex()==funding['assignment'] and payload[136:200].hex()==elected['operator']
       and payload[200:264].hex()==elected['bond']['transactionId']
       and int.from_bytes(payload[264:268],'little')==elected['bond']['index'] and payload[268]==seat,
       'signed KEY06 payload changes actual successor identity/seat/owner Bond')
  need(payload[8+BODY:8+BODY+PROPOSAL].hex()==prep['reviews'][seat]['proposalHex'],'signed KEY06 changes reviewed original proposal bytes')
  wire.canonical_payer(tx)
  need(tx['subnetworkId']==wire.LIFECYCLE and len(tx['inputs'])==len(tx['outputs'])==1
       and tx['inputs'][0]['previousOutpoint']==coin['outpoint']
       and tx['outputs'][0]=={'value':quote['changeSompi'],'scriptPublicKey':coin['utxoEntry']['scriptPublicKey']}
       and coin['utxoEntry']['amount']-tx['outputs'][0]['value']==quote['feeSompi']
       and 0<quote['feeSompi']<=grant['feeCap']==5000000,'signed KEY06 fee/output differs from separate grant')
  need(txid not in expected and point(coin['outpoint']) not in grants,'KEY06 repeats a transaction or fee coin')
  expected[txid]=tx;grants[point(coin['outpoint'])]=coin;addresses.add(coin['address'])
  public.append({'seat':seat,'txid':txid,'feeSompi':quote['feeSompi'],'signedPacket':packet_ref,'coin':coin,
   'commandResults':[receipts[2*seat],receipts[2*seat+1],receipts[8+seat]],'transaction':tx})
 need(set(grants)==set(ledger['outpoints']),'KEY06 input set differs from allocated tails')
 with ExitStack() as locks:
  paths=[E.parent/'mac-devnet-2b67d21d6/target/.palw-native-validation.lock',
         E.parent/'t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock']
  for path in paths:
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  observations=[]
  with ctx.peers() as peers:
   snap,rows=ctx.snapshot(peers,True)
   need(snap['fleet']['checkpoint']==head and snap['calendar']==cal,'selected source moved since original KEY06 preparation')
   for seat in range(4):
    ident=bytes.fromhex(funding['assignment'])+bytes([seat])
    need(b'TB1/common-role/keys/v1/'+ident not in rows and b'TB1SCN01'+ident not in rows,
         'KEY06 partly selected already; inspect retained acceptance instead of recreating a submission plan')
   for node,peer in enumerate(peers,1):
    dag=peer.call('getBlockDagInfo');need(dag['sink']==head['block'],'source drift before pending capture')
    pool=peer.call('getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})['mempoolEntries']
    targets={};additional=[];spent={}
    for entry in pool:
     need(isinstance(entry,dict) and entry.get('is_orphan') is False,
          'native mempool requires is_orphan false; missing, alternate or orphan entries are refused')
     tx=wire.core(entry['transaction']);wire.encode(tx)
     for inp in tx['inputs']:spent.setdefault(point(inp['previousOutpoint']),[]).append(tx['id'])
     if tx['id'] in expected:
      need(entry['is_orphan'] is False and tx==expected[tx['id']] and tx['id'] not in targets,
           'actual pending KEY06 bytes differ, are orphaned, or duplicate')
      target=next(x for x in public if x['txid']==tx['id'])
      need(entry['fee']==target['feeSompi'],'native pending KEY06 fee differs from actual unsigned quote')
      targets[tx['id']]={'transaction':tx,'feeSompi':entry['fee']}
     else:additional.append({'id':tx['id'],'transaction':tx,'fee':entry['fee'],'isOrphan':entry['is_orphan']})
    need(set(targets)==set(expected),'not all four exact native KEY06 transactions are pending on every node')
    need(all(spent[k]==[txid] for txid,tx in expected.items() for k in [point(tx['inputs'][0]['previousOutpoint'])]),
         'pending transaction collides with a KEY06 fee input')
    coins=peer.call('getUtxosByAddresses',{'addresses':sorted(addresses)})['entries'];bonds=[]
    for key,coin in grants.items():
     need(coin in coins,'exact pending KEY06 input is no longer selected/unspent')
     detail=peer.call('getPalwBondDetail',{'bond':key});need(detail['available'] and not detail['found'],'KEY06 fee input is a responsibility Bond')
     u=coin['outpoint'];need(b'G14SOWN2'+bytes.fromhex(u['transactionId'])+u['index'].to_bytes(4,'big') not in rows,
                              'KEY06 fee input became supplier-reserved');bonds.append(detail)
    template=peer.call('getBlockTemplate',{'payAddress':sorted(addresses)[0],'extraData':[]})
    header=template['block']['header'];need(template['isSynced'] and head['block'] in header['parentsByLevel'][0]
      and header['blueScore']==head['blue']+1 and head['daa']<=header['daaScore']<scope['beforeDaa'],
      'native actual candidate template is outside reviewed KEY06 source/bounds')
    previews=[]
    for row in public:
     key=f"{head['block']}/{header['daaScore']}/{row['transaction']['payload']}"
     response=peer.call('getPalwFenceSchedule',{'view':'tb1-key-binding-preview','key':key})
     need(response['available'] and response['found'],'native signed KEY06 preview rejected actual bytes')
     value=json.loads(response['viewJson'],object_pairs_hook=pairs)
     need(value['point']==head['block'] and value['candidateDaa']==header['daaScore']
          and value['committedRoot']==header['palwStateRoot'],'native KEY06 preview source/template root differs')
     previews.append(value)
    need(peer.call('getBlockDagInfo')==dag,'source drift during read-only KEY06 capture')
    observations.append({'node':node,'sourceDag':dag,'pending':targets,'additionalPending':additional,
     'publicCoins':coins,'publicBondChecks':bonds,'templateHeader':header,'signedBindingPreviews':previews})
   need(all(o['pending']==observations[0]['pending'] and o['signedBindingPreviews']==observations[0]['signedBindingPreviews']
        and o['templateHeader']['daaScore']==observations[0]['templateHeader']['daaScore'] for o in observations),
        'four native KEY06 pending/preview/candidate views differ')
   after,_=ctx.snapshot(peers,True);need(after==snap,'source changed during pending proof')
  for item in helpers+[command_ref,funding_ref,scope_ref]+receipts:checked(item)
  a.out.mkdir(mode=0o700)
  proof=save(a.out/'native-pending.json',{'schema':'same-claim-native-key06-pending-v1','helper':ref(Path(__file__).resolve()),
   'authorityVerifier':{'path':str(E/'native_key06_primary_authority_v2.py'),'sha256':PINS['native_key06_primary_authority_v2.py']},
   'commands':command_ref,'funding':funding_ref,'workerScope':scope_ref,'source':head,'candidate':scope['candidate'],
   'nativeSourcePins':NATIVE,'fourNodes':observations,'transactions':public,'allFourExactPending':True,
   'allFourNativeSignedBindingPreviews':True,'selectedAcceptanceVerified':False,
   'privateKeyReads':0,'signatures':0,'submissions':0,'clockWrites':0,'processChanges':0})
  plan={'schema':'same-claim-native-worker-future-advance-plan-v1','purpose':'Accept four exact retained KEY06 seat bindings and native proof tails',
   'runtimeContext':scope['runtimeContext'],'parent':{k:head[k] for k in ('block','blue','daa')},'mode':'transactions',
   'children':a.maximum_children,'minimumChildren':3,'beforeBlue':scope['beforeBlue'],'beforeDaa':scope['beforeDaa'],
   'stopAtDaa':None,'stopAtSuccessor':True,'maxWallSeconds':a.max_wall_seconds,
   'transactions':[{'txid':r['txid'],'kind':'successor-key06','feeSompi':r['feeSompi'],
     'publicEvidence':[r['signedPacket'],proof,funding_ref,funding['sourceEvidence'],prep_ref,*r['commandResults']]} for r in public],
   'addresses':sorted(addresses|{r['payerAddress'] for r in scope['fees']}),
   'boundsEvidence':[scope_ref,scope['sourceEvidence'],proof,prep_ref],
   'queriesBefore':[],'queriesEach':[],'queriesAfter':[],'workerScope':scope_ref}
  saved=save(a.out/'advance-plan.json',plan)
  result=save(a.out/'preparation.json',{'schema':'same-claim-native-key06-plan-preparation-v1','helper':ref(Path(__file__).resolve()),
   'plan':saved,'pending':proof,'pacer':{'path':str(E/'advance_same_claim_workers_future_v7.py'),'sha256':PINS['advance_same_claim_workers_future_v7.py']},
   'source':head,'assignment':funding['assignment'],'transactionIds':[r['txid'] for r in public],
   'exactAllFourFeeSompi':sum(r['feeSompi'] for r in public),'nativeSelectedAcceptance':False,
   'next':'Root must run the pinned future pacer review and execute; then inspect four native selected KEY06 and consent rows.'})
  print(json.dumps({'plan':saved,'preparation':result,'pending':proof,'selectedAcceptanceVerified':False}),flush=True)
if __name__=='__main__':main()
