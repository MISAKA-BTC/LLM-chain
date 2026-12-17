#!/usr/bin/env python3
"""Offline integration boundary tests; synthetic public evidence, no native calls.

This script never invokes controller main(), a native binary, RPC, key loading,
signing, submission, clock or node operations. It does not certify a live run.
"""
from pathlib import Path
from types import SimpleNamespace
import ast,copy,hashlib,importlib.util,json,struct,tempfile

E=Path(__file__).resolve().parent
results=[]
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def reference(p):return {'path':str(p),'sha256':sha(p)}
def put(p,v):
 p.parent.mkdir(parents=True,exist_ok=True);p.write_text(json.dumps(v,sort_keys=True));return reference(p)
def module(name):
 p=E/name;ast.parse(p.read_text());s=importlib.util.spec_from_file_location(name[:-3],p)
 m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def check(name,f):f();results.append({'name':name,'status':'PASS'})
def equal(a,b):assert a==b,(a,b)
def refuses(f):
 try:f()
 except (RuntimeError,ValueError,KeyError):return
 raise AssertionError('invalid synthetic authority accepted')
def hid(n):return (bytes([n])*64).hex()

s=module('prepare_native_worker_scope_gc2_v1.py');g=module('advance_same_claim_workers_gc2_v1.py')
m=module('native_gc2_worker_packets_v1.py');w=module('native_worker_wire.py')
# Reuse only the preexisting pure native-byte fixture, never its top-level driver.
tree=ast.parse((E/'review_native_gc2_worker_v2.py').read_text())
defs=[x for x in tree.body if isinstance(x,ast.FunctionDef) and x.name in ('hid','fixture')]
ns={'m':m,'w':w,'struct':struct,'hashlib':hashlib,'q':lambda n:struct.pack('<Q',n)}
exec(compile(ast.Module(body=defs,type_ignores=[]),'<native-public-fixture-only>','exec'),ns)
rows,contract,points,key=ns['fixture']()

def functions(path):
 return {n.name:ast.dump(n,include_attributes=False) for n in ast.parse(path.read_text()).body if isinstance(n,ast.FunctionDef)}
for old,new,unchanged in [
 ('prepare_native_worker_scope_future_v2.py','prepare_native_worker_scope_gc2_v1.py',('authenticated_rows','certified_successor_opening','boundary_scope')),
 ('advance_same_claim_workers_future_v2.py','advance_same_claim_workers_gc2_v1.py',('normal_plan','validate_plan','native_four','pool_state','selected_block','event_eligibility','public_rows','native_eligibility','native_stages','cho_progress','calendar_progress','future_boundary','successor_completion','target_state','advance_edge')),
 ('advance_same_claim_paid_groups_v3.py','advance_same_claim_paid_groups_gc2_v1.py',('boot','worker_plan','validate_plan','group_binding','selected_original_binding','group_gate','past_chain','verify_new_group')),
 ('prepare_native_paid_group_plan_v2.py','prepare_native_paid_group_plan_gc2_v1.py',('main',))]:
 a,b=functions(E/old),functions(E/new)
 check('preserve_existing_native_path_'+old,lambda a=a,b=b,names=unchanged:equal({n:a[n] for n in names},{n:b[n] for n in names}))
for old,new,name,before,after in [
 ('advance_same_claim_workers_future_v2.py','advance_same_claim_workers_gc2_v1.py','observe',
  'def observe(c,p,b,w,issued,*,templates=True,queries=(),full=None):',
  "def observe(c,p,b,w,issued,*,templates=True,queries=(),full=None):\n c['gc2ReadHistory']=copy.deepcopy(issued)"),
 ('advance_same_claim_paid_groups_v3.py','advance_same_claim_paid_groups_gc2_v1.py','main',
  " issued=h['issued'];included=h['included'];authorized=h['authorizations'];edges=h['edges'];new_edges=[];groups=h['groups'];primary=h['intents']",
  " issued=h['issued'];included=h['included'];authorized=h['authorizations'];edges=h['edges'];new_edges=[];groups=h['groups'];primary=h['intents']\n c.update(gc2ReadAuthorities=authorized,gc2ReadPrimary=primary)")]:
 expected=next(n for n in ast.parse((E/old).read_text().replace(before,after)).body if isinstance(n,ast.FunctionDef) and n.name==name)
 actual=functions(E/new)[name]
 check('exact_observation_only_link_'+name,lambda actual=actual,expected=expected:equal(actual,ast.dump(expected,include_attributes=False)))

with tempfile.TemporaryDirectory(prefix='gc2-controller-public-fixture-') as tmp:
 base=Path(tmp);s.EV=base/'evidence';s.F=base/'fleet'
 attempt=s.EV/'series/attempt-01';job=put(attempt/'job.json',{'genesis':contract['round']['genesis'],'assignment':hid(22),'slot':1})
 put(attempt/'opening-bounds.json',{'slot':contract['slot']})
 head={'block':hid(50),'blue':300,'daa':100,'genesis':contract['round']['genesis']}
 cal={'assignment':hid(22)};protected={};files=[];workers=[]
 for n in (1,3,4):
  value={'version':2,'genesis':head['genesis'],'profile':contract['protocolProfile'],'workerActor':hid(60+n),
         'workerSeed':'SYNTHETIC_PATH_NOT_READ','model':'SYNTHETIC_MODEL_NOT_READ'}
  live=s.F/f'node-{n}/journal/gc2-panel-worker.json';proposed=attempt/f'worker-stage/node-{n}-gc2-panel-worker.json'
  put(live,value);put(proposed,value);files.append({'target':str(live),'previous':None,'proposed':reference(proposed)})
  workers.append({'node':n,'actor':value['workerActor'],'enrollment':hid(70+n)})
  protected.setdefault(str(live.parent),{})[live.name]={'bytes':live.stat().st_size,'sha256':sha(live)}
 entries=[{'assignment':contract['slot'],'packet':name,'outpoint':'gc2-reservation'} for name in m.packet_names()]
 entries.append({'assignment':contract['slot'],'packet':'gc2-panel-c1.packet','outpoint':hid(80)+':0'})
 fee={'genesis':head['genesis'],'maximum_fee_sompi':700000,'entries':entries}
 live=s.F/'node-2/journal/common-fees-next.json';proposed=attempt/'worker-stage/node-2-common-fees-next.json'
 put(live,fee);put(proposed,fee);files.append({'target':str(live),'previous':None,'proposed':reference(proposed)})
 protected[str(live.parent)]={live.name:{'bytes':live.stat().st_size,'sha256':sha(live)}}
 stage={'assignment':cal['assignment'],'source':head,'slot':contract['slot'],'namedPackets':165,
        'runtimeFilesChanged':0,'requiresControlledRestart':True,'reservedServiceUnits':101,
        'selectedFunding':{'reservation':contract['reservation'],'slot':contract['slot'],'funded':True,'point':head['block']},
        'workers':workers,'files':files}
 stage_path=attempt/'worker-stage/install-review.json';install=put(stage_path,stage)
 c={'protectedTrees':protected,'contextRef':{'path':'SYNTHETIC_RUNTIME_NOT_READ','sha256':'0'*64}}
 native=put(base/'typed-install/native.json',{'stageReference':install,'job':job,'contract':contract})
 op=put(base/'typed-install/operation.json',{'schema':'same-claim-gc2-runtime-install-operation-v1','status':'PASS',
    'helper':{'path':str(s.OWNER),'sha256':s.OWNER_SHA},'receiptProducer':{'path':str(s.OWNER),'sha256':s.OWNER_SHA},'nativeInstallation':native})
 c['gc2Installation']={'stage':install,'job':job,'nativeInputs':native,'operation':op}
 call=lambda:s.gc2_installed_group(c,rows,head,cal,reference(stage_path),job,'misakadev:synthetic',m)
 group=call();scope={'gc2Contracts':{contract['slot']:contract},'gc2Groups':[group],
  'maximumGc2WorkerTransactions':group['maximumPayments'],'maximumAllGc2FeeSompi':group['maximumAllFeeSompi']}
 check('installed165_routes_keep_C1_outside_scope',lambda:equal((len(group['entries']),group['c1Excluded'],group['maximumPayments']),(165,True,101)))
 check('original_fee_ceiling_uses101_payments',lambda:equal(group['maximumAllFeeSompi'],70700000))
 binding=c.pop('gc2Installation');check('protected_files_without_typed_install_receipt_refused',lambda:refuses(call));c['gc2Installation']=binding
 old=copy.deepcopy(protected);protected[str(live.parent)].pop(live.name)
 check('staging_without_authenticated_runtime_installation_refused',lambda:refuses(call));protected.clear();protected.update(old)
 changed=copy.deepcopy(stage);changed['selectedFunding']['funded']=False;put(stage_path,changed)
 check('unfunded_native_contract_refused',lambda:refuses(call));put(stage_path,stage)
 changed=copy.deepcopy(stage);changed['slot']=hid(99);put(stage_path,changed)
 check('different_installed_slot_refused',lambda:refuses(call));put(stage_path,stage)
 changed=copy.deepcopy(stage);changed['reservedServiceUnits']=102;put(stage_path,changed)
 check('signed_service_count_increase_refused',lambda:refuses(call));put(stage_path,stage)
 coin={'address':group['payerAddress'],'outpoint':points[0],'utxoEntry':{'amount':1000000,'scriptPublicKey':group['payerScriptPublicKey'],'isCoinbase':False}}
 coins=[[copy.deepcopy(coin)] for _ in range(4)]
 check('actual_four_sponsor_coin_inventories',lambda:equal(s.gc2_group_coins(group,coins),[coin]))
 bad=copy.deepcopy(coins);bad[3][0]['utxoEntry']['amount']+=1
 check('one_peer_sponsor_coin_disagreement_refused',lambda:refuses(lambda:s.gc2_group_coins(group,bad)))
 bad=copy.deepcopy(coins)
 for items in bad:items[0]['utxoEntry']['scriptPublicKey']='wrong-owner'
 check('sponsor_address_script_mismatch_refused',lambda:refuses(lambda:s.gc2_group_coins(group,bad)))

 scope['gc2Contracts']={contract['slot']:contract}
 route=lambda raw:g.gc2_route({'payload':raw.hex()},scope,m)
 check('reference_route_uses_exact_original_slot',lambda:equal(route(b'GC2PREP1'+bytes.fromhex(contract['slot'])),(contract['slot'],'gc2-preparation.packet')))
 raw=b'TB1RDY01'+struct.pack('>I',64)+bytes.fromhex(contract['roundRef'])+struct.pack('>II',1,2)
 check('ready_route_uses_original_round_and_seats',lambda:equal(route(raw),(contract['slot'],'gc2-ready-1-2.packet')))
 check('other_round_not_granted',lambda:equal(route(raw[:12]+bytes.fromhex(hid(99))+raw[76:]),None))
 check('truncated_ready_refused',lambda:refuses(lambda:route(raw[:80])))
 check('C1_not_silently_granted',lambda:equal(route(b'GC2PAN01'+bytes(64)),None))
 scope['gc2Contracts'][hid(99)]=contract
 check('ambiguous_round_refused',lambda:refuses(lambda:route(raw)));scope['gc2Contracts'].pop(hid(99))
 packet={'slot':contract['slot'],'reservation':contract['reservation'],'packet':'gc2-preparation.packet','stage':4}
 authorization={'kind':'native-gc2-worker','packet':packet,'journal':{'feeSompi':100}}
 check('one_original_gc2_payment_budget',lambda:equal(g.gc2_authority_budget({'a':authorization},scope)['namedRoutes'],1))
 check('duplicate_same_route_refused',lambda:refuses(lambda:g.gc2_authority_budget({'a':authorization,'b':authorization},scope)))
 over={str(i):{'kind':'native-gc2-worker','packet':dict(packet,packet='route-'+str(i)),'journal':{'feeSompi':1}} for i in range(4)}
 check('signed_stage4_quota_refused',lambda:refuses(lambda:g.gc2_authority_budget(over,scope)))

 producer=hid(101);consumer=hid(102);script='original-owner';output={'value':1000,'scriptPublicKey':script}
 issued={producer:{'inputs':[],'outputs':[output]},consumer:{'inputs':[{'previousOutpoint':{'transactionId':producer,'index':0}}],'outputs':[]}}
 authority={producer:copy.deepcopy(authorization),consumer:copy.deepcopy(authorization)}
 authority[consumer]['journal']['inputs']=[{'outpoint':{'transactionId':producer,'index':0},'utxoEntry':{'amount':1000,'scriptPublicKey':script,'isCoinbase':False}}]
 included={producer:0,consumer:2};complete={producer:True,consumer:True}
 spent=lambda:g.gc2_spent_change(producer,0,issued,included,authority,complete)
 check('same_reservation_change_requires_later_accepted_payment',lambda:equal(spent()['consumer'],consumer))
 authority[consumer]['packet']['reservation']=hid(99)
 check('cross_reservation_change_reuse_refused',lambda:refuses(spent));authority[consumer]['packet']['reservation']=contract['reservation']
 complete[consumer]=False;check('unproved_change_consumer_refused',lambda:refuses(spent));complete[consumer]=True
 included[consumer]=1;check('unaccepted_parent_change_reuse_refused',lambda:refuses(spent));included[consumer]=2
 authority[producer]['kind']='reviewed-ordinary'
 check('ordinary_output_unspent_invariant_preserved',lambda:refuses(spent));authority[producer]['kind']='native-gc2-worker'
 authority[consumer]['journal']['inputs'][0]['utxoEntry']['amount']=999
 check('change_value_mismatch_refused',lambda:refuses(spent))

 # Native paid decoder is separately covered by67 prior tests. Here exercise its
 # integration against source/acceptance identity, normal history, fee and bytes.
 tx={'version':0,'inputs':[],'outputs':[],'lockTime':0,'subnetworkId':w.LIFECYCLE,'gas':0,'payload':'','mass':0,'id':'00'*64}
 tx['id']=w.transaction_id(tx);txid=tx['id'];parent=hid(110)
 headers=[{'block':hid(111+i),'parent':parent if i==0 else hid(110+i),'blue':11+i,'daa':20+i} for i in range(3)]
 edge_refs=[]
 for i,h in enumerate(headers):
  before={'checkpoint':{'block':h['parent']},'selectedTransactions':{txid:{k:v for k,v in tx.items() if k!='id'}} if i==0 else {}}
  after={'checkpoint':h};bref=put(base/f'edge-{i}/before.json',before);aref=put(base/f'edge-{i}/after.json',after)
  edge_refs.append(put(base/f'edge-{i}/result.json',{'before':bref,'after':aref}))
 paid={'payment':{'source':{k:headers[0][k] for k in ('block','blue','daa')},
   'accepted':{k:headers[1][k] for k in ('block','blue','daa')},'feeSompi':100},'sourceEvent':{'parent':parent}}
 body=[tx]
 histories=[{'removedChainBlockHashes':[],'acceptedTransactionIds':[{'acceptingBlockHash':headers[1]['block'],'acceptedTransactionIds':[txid]}]}]*4
 native=SimpleNamespace(accepted_payment=lambda *a:copy.deepcopy(paid),canonical_tx=lambda v,wire:v)
 ctx={'gc2Module':native,'workerScope':scope};final={'checkpoint':headers[-1]}
 auth={txid:copy.deepcopy(authorization)}
 g.public_rows=lambda c,h:{'rows':{},'proofReference':{'synthetic':True}}
 def selected(c,head,block):
  h=next(v for v in headers if v['block']==block)
  b={'header':{'hash':block,'blueScore':h['blue'],'daaScore':h['daa']},'transactions':body if block==headers[0]['block'] else []}
  return [b]*4,b
 g.selected_block=selected;g.native_four=lambda *a:histories
 effects=lambda:g.gc2_native_effects(ctx,final,w,auth,{txid:0},edge_refs,{txid:True})
 check('GC2_paid_effect_requires_four_selected_source_and_acceptance',lambda:equal(len(effects()),1))
 paid['payment']['feeSompi']=101
 check('paid_fee_must_equal_preserved_pre_source_journal',lambda:refuses(effects));paid['payment']['feeSompi']=100
 paid['payment']['accepted']['blue']=99
 check('paid_accepted_context_must_match_actual_header',lambda:refuses(effects));paid['payment']['accepted']['blue']=headers[1]['blue']
 histories[0]['acceptedTransactionIds'].append(copy.deepcopy(histories[0]['acceptedTransactionIds'][0]))
 check('ordinary_acceptance_duplicate_refused',lambda:refuses(effects));histories[0]['acceptedTransactionIds'].pop()
 body[0]=dict(tx,payload='00')
 check('actual_selected_signed_body_change_refused',lambda:refuses(effects))

report={'schema':'same-claim-gc2-controller-offline-review-v1','status':'PASS','passed':len(results),'checks':results,
 'syntheticPublicEvidenceOnly':True,'nativeCalls':0,'runtimeActions':0,'keyReads':0,'signatures':0,'submissions':0,
 'actualRuntimeInstallationVerified':False,'actualGc2ProgressVerified':False,'actualSettlementVerified':False,
 'files':{name:sha(E/name) for name in ['prepare_native_worker_scope_gc2_v1.py','advance_same_claim_workers_gc2_v1.py',
  'advance_same_claim_paid_groups_gc2_v1.py','prepare_native_paid_group_plan_gc2_v1.py','native_gc2_worker_packets_v1.py']}}
print(json.dumps(report,indent=2))
