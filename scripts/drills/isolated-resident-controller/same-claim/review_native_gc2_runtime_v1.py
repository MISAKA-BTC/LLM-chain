#!/usr/bin/env python3
"""Offline public-boundary and interrupted-install tests for new GC2 adapters.

Only synthetic public packets/configurations and temporary dummy custody paths.
No native binaries, RPC, signing, submitted transactions, real keys, processes,
clock files, fleet journals or databases are used. This is not live evidence.
"""
from pathlib import Path
from types import SimpleNamespace
import ast,copy,hashlib,importlib.util,json,os,struct,tempfile,sys,io
from contextlib import redirect_stdout

E=Path(__file__).resolve().parent;checks=[]
def digest(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def reference(p):return {'path':str(p),'sha256':digest(p)}
def put(p,value):
 p.parent.mkdir(parents=True,exist_ok=True);p.write_text(json.dumps(value,sort_keys=True));p.chmod(0o600);return reference(p)
def raw(p,value):
 p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(value);p.chmod(0o600);return reference(p)
def module(name):
 s=importlib.util.spec_from_file_location(name[:-3],E/name);v=importlib.util.module_from_spec(s);s.loader.exec_module(v);return v
def equal(a,b):assert a==b,(a,b)
def check(name,f):f();checks.append({'name':name,'status':'PASS'})
def refuses(f):
 try:f()
 except (RuntimeError,ValueError,KeyError,IndexError,AssertionError):return
 raise AssertionError('unsafe synthetic boundary accepted')
def hid(n):return (bytes([n])*64).hex()
def h(n):return bytes.fromhex(hid(n))
def q(n):return struct.pack('<Q',n)
u=module('native_gc2_runtime_install_v1.py');r=module('restart_same_claim_gc2_v1.py')
g=module('advance_same_claim_workers_gc2_v1.py');b=module('advance_same_claim_current_gc2_v1.py')
m=module('native_gc2_worker_packets_v1.py');w=module('native_worker_wire.py')

def function_nodes(path):return {n.name:n for n in ast.parse(Path(path).read_bytes()).body if isinstance(n,ast.FunctionDef)}
old=function_nodes(E/'restart_same_claim_cohort_locks_v6.py');new=function_nodes(E/'restart_same_claim_gc2_v1.py')
for name,n in old.items():
 actual=copy.deepcopy(new[{'main':'ordinary_main','current_context':'ordinary_current_context'}.get(name,name)])
 actual.name=name
 check('preserved_ordinary_runtime_'+name,lambda actual=actual,n=n:equal(ast.dump(actual,include_attributes=False),ast.dump(n,include_attributes=False)))
old_base=function_nodes(E/'advance_same_claim_current_locks_v6.py');new_base=function_nodes(E/'advance_same_claim_current_gc2_v1.py')
check('ordinary_points_for_still_rejects_all_dependencies',lambda:equal(ast.dump(old_base['points_for'],include_attributes=False),ast.dump(new_base['points_for'],include_attributes=False)))
expected=(E/'advance_same_claim_current_locks_v6.py').read_text().replace('   wanted=points_for(expected)',
 "   collector=c.get('gc2ObservationPoints')\n   need(collector is None or callable(collector),'GC2 observation collector must be an internal scoped function')\n   wanted=points_for(expected) if collector is None else collector(expected)")
expected_observe=next(n for n in ast.parse(expected).body if isinstance(n,ast.FunctionDef) and n.name=='observe')
check('base_observe_only_adds_scoped_read_collector',lambda:equal(ast.dump(expected_observe,include_attributes=False),ast.dump(new_base['observe'],include_attributes=False)))

# An admitted public opening includes original bytes. Native consensus proves
# signatures/fee acceptance; this decoder must not silently alter that origin.
profile=hid(1);registration=hid(2);model=hid(3);worker=bytes([7])*2592;slot=7
terms=struct.pack('<H',2)+bytes.fromhex(profile+registration)+q(slot)+bytes.fromhex(model)+h(4)+struct.pack('<I',0)+worker
terms+=b''.join(q(v) for v in (1,10000000000,10000000000,90,150,200))+h(8)+struct.pack('<H',2)
assert len(terms)==2976
packet=b'MSKGC2P2'+terms+struct.pack('<I',7)+b'context'+struct.pack('<I',10)+b'descriptor'+bytes([9])*13881
eid=hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-id/v2'+terms).hexdigest()
scope=hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-scope/v2'+bytes.fromhex(profile+registration)+q(slot)).digest()
packet_commit=hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-packet/v2'+struct.pack('<I',len(packet))+packet).digest()
origin=struct.pack('<H',2)+h(20)+h(21)+h(22)+q(100)+q(200)+q(5)+h(23)+struct.pack('<I',1)+h(24)+packet_commit+h(25)+q(1000)+q(95)
assert len(origin)==494
key=b'gc2/panel-enrollment/v2/'+scope+bytes.fromhex(eid);rows={key:origin+struct.pack('<I',len(packet))+packet}
parse=lambda:u.enrollment(rows,profile,registration,slot,eid,worker.hex(),model,{'daa':100},m)
proof=parse()
check('native_panel_origin494_terms2976_and_three_signature_bytes',lambda:equal((proof['origin']['actualFee'],proof['terms']['positions'],proof['terms']['workerKey']),(1000,2,worker.hex())))
check('native_panel_wrong_worker_refused',lambda:refuses(lambda:u.enrollment(rows,profile,registration,slot,eid,(bytes([8])*2592).hex(),model,{'daa':100},m)))
check('native_panel_expired_original_duty_refused',lambda:refuses(lambda:u.enrollment(rows,profile,registration,slot,eid,worker.hex(),model,{'daa':150},m)))
check('native_panel_different_original_model_refused',lambda:refuses(lambda:u.enrollment(rows,profile,registration,slot,eid,worker.hex(),hid(99),{'daa':100},m)))
saved=rows[key];rows[key]=saved[:-1]+bytes([saved[-1]^1]);check('native_panel_original_payload_mutation_refused',lambda:refuses(parse));rows[key]=saved
rows[key]=saved[:478]+bytes(8)+saved[486:];check('native_panel_zero_original_fee_refused',lambda:refuses(parse));rows[key]=saved
rows[key]=saved+b'\0';check('native_panel_trailing_bytes_refused',lambda:refuses(parse));rows[key]=saved

fee_slot=hid(60);c1=hid(61)+':0';oldfee={'genesis':hid(62),'maximum_fee_sompi':700000,
 'entries':[{'assignment':hid(63),'packet':'old-duty-'+str(i),'outpoint':hid(64)+':'+str(i)} for i in range(61)]}
newfee=copy.deepcopy(oldfee);newfee['entries'] += [{'assignment':fee_slot,'packet':name,'outpoint':'gc2-reservation'} for name in m.packet_names()]
newfee['entries'].append({'assignment':fee_slot,'packet':'gc2-panel-c1.packet','outpoint':c1})
fee=lambda value:u.validate_fee_append(oldfee,value,copy.deepcopy(oldfee),fee_slot,c1,m)
check('exact61_prefix_plus165_reservation_and_explicitC1',lambda:equal((fee(newfee)['previousEntries'],fee(newfee)['appendedReservationRoutes']),(61,165)))
bad=copy.deepcopy(newfee);bad['entries'][0],bad['entries'][1]=bad['entries'][1],bad['entries'][0]
check('old_TB1_fee_prefix_reorder_refused',lambda:refuses(lambda:fee(bad)))
bad=copy.deepcopy(newfee);bad['maximum_fee_sompi']+=1;check('native_fee_cap_increase_refused',lambda:refuses(lambda:fee(bad)))
bad=copy.deepcopy(newfee);bad['entries'][-1]['outpoint']='gc2-reservation';check('C1_reserved_alias_refused',lambda:refuses(lambda:fee(bad)))
bad=copy.deepcopy(newfee);bad['entries'].append(copy.deepcopy(bad['entries'][-1]));check('extra_installed_route_refused',lambda:refuses(lambda:fee(bad)))
check('same_slot_cannot_be_installed_again',lambda:refuses(lambda:u.validate_fee_append(newfee,newfee,oldfee,fee_slot,c1,m)))
service_contract={'originalFeeInputs':[{'transactionId':hid(65),'index':0}],
 'policy':{'feesPerServiceUnit':700000,'stages':[{'units':101}]}}
service_coin={'outpoint':service_contract['originalFeeInputs'][0],'utxoEntry':{'scriptPublicKey':'original-sponsor','isCoinbase':False,'amount':70701000}}
funds=lambda:u.original_fee_inventory(service_contract,[service_coin],'original-sponsor',c1)
check('original_native_fee_coins_cover_finite_signed_ceiling',lambda:equal(funds()['minimumRetainedChangeSompi'],1000))
service_coin['utxoEntry']['amount']=70700000;check('original_fee_budget_with_no_positive_change_refused',lambda:refuses(funds));service_coin['utxoEntry']['amount']=70701000
service_coin['utxoEntry']['isCoinbase']=True;check('coinbase_cannot_supply_original_service_budget',lambda:refuses(funds));service_coin['utxoEntry']['isCoinbase']=False
check('service_input_cannot_also_fund_explicitC1',lambda:refuses(lambda:u.original_fee_inventory(service_contract,[service_coin],'original-sponsor',hid(65)+':0')))

# Dependent reads permit only an already authorized GC2 producer, while ordinary
# validation and native later acceptance remain separate required gates.
def tx(payload,inputs,outputs):
 v={'version':0,'inputs':inputs,'outputs':outputs,'lockTime':0,'subnetworkId':w.LIFECYCLE,'gas':0,'payload':payload.hex(),'mass':0,'id':'00'*64}
 v['id']=w.transaction_id(v);return v
source={'previousOutpoint':{'transactionId':hid(70),'index':0},'signatureScript':'','sequence':(1<<64)-1,'sigOpCount':1}
producer=tx(b'GC2PREP1'+bytes.fromhex(fee_slot),[source],[{'value':1000,'scriptPublicKey':'000051'}])
consumer=tx(b'GC2CLS01'+bytes.fromhex(fee_slot),[dict(source,previousOutpoint={'transactionId':producer['id'],'index':0})],[])
transaction=lambda t:{k:v for k,v in t.items() if k!='id'}
txs={producer['id']:transaction(producer),consumer['id']:transaction(consumer)}
authority={'kind':'native-gc2-worker','packet':{'slot':fee_slot,'reservation':hid(71)},'journal':{'nativeBorshSha256':hashlib.sha256(w.encode(producer)).hexdigest()}}
ctx={'gc2Module':m,'workerScope':{'gc2Contracts':{fee_slot:{'reservation':hid(71),'roundRef':hid(72)}}},
     'gc2ReadHistory':{producer['id']:transaction(producer)},'gc2ReadAuthorities':{producer['id']:authority},'gc2ReadPrimary':{}}
points=lambda:g.gc2_observation_points(ctx,txs,b,w)
check('serialized_same_slot_change_can_be_read_once',lambda:equal(len(points()),2))
check('unchanged_ordinary_collector_rejects_same_chain',lambda:refuses(lambda:b.points_for(txs)))
saved_auth=copy.deepcopy(authority);authority['kind']='reviewed-ordinary';check('ordinary_producer_dependency_refused',lambda:refuses(points));authority.clear();authority.update(saved_auth)
oldhistory=ctx['gc2ReadHistory'];ctx['gc2ReadHistory']={};check('pending_unretained_producer_dependency_refused',lambda:refuses(points));ctx['gc2ReadHistory']=oldhistory
ctx['gc2ReadPrimary'][consumer['id']]={};check('ordinary_primary_consumer_cannot_reuse_gc2_change',lambda:refuses(points));ctx['gc2ReadPrimary'].clear()
txs[consumer['id']]['payload']=(b'GC2CLS01'+bytes.fromhex(hid(99))).hex();check('other_slot_dependent_read_refused',lambda:refuses(points));txs[consumer['id']]['payload']=consumer['payload']
authority['journal']['nativeBorshSha256']='0'*64;check('changed_historical_signed_body_refused',lambda:refuses(points));authority.clear();authority.update(saved_auth)
txs[hid(73)]=copy.deepcopy(txs[consumer['id']]);check('duplicate_input_consumer_refused',lambda:refuses(points));txs.pop(hid(73))

with tempfile.TemporaryDirectory(prefix='gc2-runtime-public-only-') as tmp:
 root=Path(tmp);u.F=root/'fleet';u.EV=root/'evidence';r.install_module=lambda:u
 # Custody validation reads only metadata from an already captured protected map.
 keypath=u.F/'node-2/keys/synthetic-not-a-real-key.seed';raw(keypath,b'PUBLIC_SYNTHETIC_DUMMY_NOT_A_KEY__'*2)
 keypath.write_bytes(b'0'*64);keypath.chmod(0o600)
 before={'protected':{str(keypath.parent):{keypath.name:{'bytes':64,'sha256':digest(keypath)}}}}
 check('retained_custody_metadata_without_private_byte_read',lambda:equal(u.custody(str(keypath),2,before)['privateContentsReadByInstallValidator'],False))
 for extent in (32,65,66):
  keypath.write_bytes(b'0'*32 if extent==32 else b'0'*64+(b'\n' if extent==65 else b'\r\n'))
  before['protected'][str(keypath.parent)][keypath.name]={'bytes':extent,'sha256':digest(keypath)}
  check('native_read_operator_seed_extent_'+str(extent),lambda extent=extent:equal(u.custody(str(keypath),2,before)['protected']['bytes'],extent))
 keypath.write_bytes(b'0'*31);before['protected'][str(keypath.parent)][keypath.name]={'bytes':31,'sha256':digest(keypath)}
 check('unsupported_seed_extent_refused',lambda:refuses(lambda:u.custody(str(keypath),2,before)))
 keypath.write_bytes(b'0'*64);before['protected'][str(keypath.parent)][keypath.name]={'bytes':64,'sha256':digest(keypath)}
 keypath.chmod(0o644);check('loose_custody_mode_refused',lambda:refuses(lambda:u.custody(str(keypath),2,before)));keypath.chmod(0o600)
 check('cross_node_custody_path_refused',lambda:refuses(lambda:u.custody(str(keypath),3,before)))
 artifact=root/'approved-model.palwtir';raw(artifact,b'SYNTHETIC PUBLIC MODEL ARTIFACT');preflight=root/'approved-preflight.json'
 put(preflight,{'argv':['--palw-class-artifact='+str(artifact),'--palw-producer-class='+model]})
 u.PRODUCER_PREFLIGHT=preflight;u.PRODUCER_PREFLIGHT_SHA=digest(preflight)
 c={'protectedInputs':{str(artifact):digest(artifact)}};cfg={'artifact':str(artifact),'modelClassId':model}
 check('model_artifact_matches_original_approved_class',lambda:equal(u.artifact_binding(c,cfg,before)['modelClassId'],model))
 cfg['modelClassId']=hid(99);check('arbitrary_protected_artifact_cannot_change_admitted_model',lambda:refuses(lambda:u.artifact_binding(c,cfg,before)));cfg['modelClassId']=model
 def fixtures(label,count=4,absent=False):
  out=root/label;out.mkdir();files=[]
  for i in range(count):
   target=out/'live'/str(i)/'gc2-public.json';proposed=out/'stage'/str(i)/'gc2-public.json'
   prior=None;previous=None
   if not absent:prior=put(target,{'old':i});previous=u.row_meta(target)
   else:target.parent.mkdir(parents=True)
   proposal=put(proposed,{'new':i})
   files.append({'target':str(target),'previous':prior,'proposed':proposal,'previousMeta':previous,'proposedMeta':u.row_meta(proposed),
                 'mode':0o600,'kind':'fees' if i==0 else 'panel'})
  return out,{'files':files}
 out,installation=fixtures('normal')
 installed=r.install_gc2_files(installation,out)
 check('all_four_files_have_durable_intent_archive_completion',lambda:equal((len(installed),len(list((out/'install').glob('*-intent.json'))),len(list((out/'install').glob('*-complete.json')))),(4,4,4)))
 times={v['target']:Path(v['target']).stat().st_mtime_ns for v in installation['files']}
 check('exact_installed_replay_does_not_replace_files',lambda:equal(r.install_gc2_files(installation,out),installed))
 check('idempotent_install_preserves_file_mtimes',lambda:equal(times,{v['target']:Path(v['target']).stat().st_mtime_ns for v in installation['files']}))
 target=Path(installation['files'][0]['target']);target.chmod(0o644)
 check('changed_runtime_permission_mode_refused',lambda:refuses(lambda:r.install_gc2_files(installation,out)));target.chmod(0o600)
 target=Path(installation['files'][0]['target']);target.write_bytes(b'UNKNOWN PUBLIC BYTES')
 check('unknown_target_bytes_hold_without_rollback',lambda:refuses(lambda:r.install_gc2_files(installation,out)))
 check('unknown_bytes_not_overwritten_by_refusal',lambda:equal(target.read_bytes(),b'UNKNOWN PUBLIC BYTES'))
 out,installation=fixtures('absent-panels',absent=True)
 installed=r.install_gc2_files(installation,out)
 check('new_panel_absence_has_no_fake_previous_archive',lambda:equal([v['previousArchive'] for v in installed],[None]*4))
 out,installation=fixtures('crash-before-second-replace');original_replace=r.os.replace;count=[0]
 def second_crash(a,b):
  count[0]+=1
  if count[0]==2:raise RuntimeError('SYNTHETIC interrupted before second replacement')
  original_replace(a,b)
 r.os.replace=second_crash
 try:check('partial_install_failure_is_reported',lambda:refuses(lambda:r.install_gc2_files(installation,out)))
 finally:r.os.replace=original_replace
 states=u.file_classification(installation['files'],r.actual_configs(installation['files']))
 check('partial_install_records_exact_first_completed_file',lambda:equal(([v['state'] for v in states],len(list((out/'install').glob('*-complete.json')))),(['installed','pending','pending','pending'],1)))
 originals={p.name:digest(p) for p in (out/'install').iterdir()}
 r.install_gc2_files(installation,out)
 check('explicit_resume_preserves_original_archive_and_intent',lambda:equal(originals,{name:digest(out/'install'/name) for name in originals}))
 out,installation=fixtures('crash-after-replace-before-receipt');original_once=r.once;failed=[False]
 def receipt_crash(p,value):
  if p.name=='00-complete.json' and not failed[0]:failed[0]=True;raise RuntimeError('SYNTHETIC interrupted completion receipt')
  return original_once(p,value)
 r.once=receipt_crash
 try:check('replace_receipt_gap_is_retained_not_hidden',lambda:refuses(lambda:r.install_gc2_files(installation,out)))
 finally:r.once=original_once
 first=Path(installation['files'][0]['target']);mtime=first.stat().st_mtime_ns
 check('replacement_gap_keeps_before_archive_and_intent',lambda:equal(((out/'install/00-previous.json').is_file(),(out/'install/00-intent.json').is_file(),(out/'install/00-complete.json').exists()),(True,True,False)))
 r.install_gc2_files(installation,out)
 check('reconciliation_seals_exact_replacement_without_rewrite',lambda:equal(first.stat().st_mtime_ns,mtime))
 # Historical reviews use retained public before-images, never the later live
 # filename. Later legitimate fee appends therefore do not corrupt lineage.
 historical=root/'historical/journal/common-fees-next.json';put(historical,oldfee)
 snap=u.public_snapshot(historical);captured={'protected':{str(historical.parent):{historical.name:u.row_meta(historical)}}}
 put(historical,newfee)
 check('historical_fee_replay_uses_exact_before_bytes_after_later_append',lambda:equal(u.snapshot_value(snap,captured),oldfee))
 tampered=copy.deepcopy(snap);tampered['rawHex']+='00'
 check('historical_before_image_byte_change_refused',lambda:refuses(lambda:u.snapshot_value(tampered,captured)))
 coin_a={'address':'misakadev:synthetic','outpoint':{'transactionId':hid(10),'index':2},'utxoEntry':{'amount':1}}
 coin_b={'address':'misakadev:synthetic','outpoint':{'transactionId':hid(9),'index':10},'utxoEntry':{'amount':2}}
 check('unordered_native_utxo_maps_compare_canonically',lambda:equal(u.canonical_inventory([coin_a,coin_b]),u.canonical_inventory([coin_b,coin_a])))
 check('duplicate_rpc_outpoint_refused_before_canonicalization',lambda:refuses(lambda:u.canonical_inventory([coin_a,coin_a])))
 left={'before':{'nodes':[]},'installation':{'rawOrdinaryC1Inventories':[[coin_a,coin_b]]*4,'ordinaryC1Inventories':[u.canonical_inventory([coin_a,coin_b])]*4}}
 right=copy.deepcopy(left);right['installation']['rawOrdinaryC1Inventories']=[[coin_b,coin_a]]*4
 check('review_to_execute_tolerates_only_inventory_order',lambda:equal(r.stable_gc2_review(left),r.stable_gc2_review(right)))
 right['installation']['rawOrdinaryC1Inventories'][0][0]['utxoEntry']['amount']+=1
 check('inventory_value_change_is_still_a_review_mismatch',lambda:equal(r.stable_gc2_review(left)==r.stable_gc2_review(right),False))
 # The empty/ROLE continuation materializer must carry the new scope and payer
 # without falling back to an old runtime owner. It remains evidence-only.
 empty=module('prepare_gc2_empty_plan_v1.py');empty.EV=root/'empty-plan-evidence';empty.EV.mkdir()
 empty.SCOPE=reference(E/'prepare_native_worker_scope_gc2_v1.py');empty.PACER=reference(E/'advance_same_claim_workers_gc2_v1.py')
 runtime_ref=put(empty.EV/'synthetic-context.json',{'synthetic':'context'});source_ref=put(empty.EV/'synthetic-source.json',{'synthetic':'source'})
 scope_path=empty.EV/'synthetic-scope.json';empty_scope={'schema':'same-claim-native-worker-gc2-scope-v1','status':'PREPARED_NOT_ADVANCED',
   'helper':empty.SCOPE,'allowedLocalPaidPackets':False,'source':{'block':hid(80),'blue':10,'daa':20},'beforeBlue':50,'beforeDaa':60,
   'runtimeContext':runtime_ref,'sourceEvidence':source_ref,'fees':[{'payerAddress':'misakadev:tb1'}],'gc2Groups':[{'payerAddress':'misakadev:gc2'}]}
 scope_ref=put(scope_path,empty_scope);saved_argv=sys.argv
 def prepare_empty(destination,scope_reference):
  sys.argv=['prepare_gc2_empty_plan_v1.py','--worker-scope',scope_reference['path'],'--worker-scope-sha256',scope_reference['sha256'],
   '--purpose','Synthetic scope boundary only','--minimum-children','1','--maximum-children','2','--out',str(destination)]
  with redirect_stdout(io.StringIO()):empty.main()
 try:
  prepare_empty(empty.EV/'plan.json',scope_ref);planned=json.loads((empty.EV/'plan.json').read_bytes())
  check('empty_native_plan_keeps_current_context_and_both_payers',lambda:equal((planned['runtimeContext'],planned['addresses']),(runtime_ref,['misakadev:gc2','misakadev:tb1'])))
  receipt=json.loads((empty.EV/'plan.preparation.json').read_bytes())
  check('empty_native_plan_pins_new_gc2_controller',lambda:equal(receipt['pacer'],empty.PACER))
  empty_scope['schema']='same-claim-native-worker-future-scope-v1';old_scope_ref=put(scope_path,empty_scope)
  check('old_untyped_scope_cannot_enter_gc2_empty_plan',lambda:refuses(lambda:prepare_empty(empty.EV/'rejected.json',old_scope_ref)))
 finally:sys.argv=saved_argv
 # Completed installation/recovery is observationally idempotent. An unknown
 # launch intent never chooses a PID or retries based on a process name.
 opdir=root/'recovery-state';opdir.mkdir();before_min={'nodes':[]};put(opdir/'before.json',before_min)
 p_min={'operationDirectory':str(opdir),'gc2Stage':{'synthetic':'stage'}};plan_min={'synthetic':'plan'};review_min={'synthetic':'review'}
 put(opdir/'intent.json',{'schema':'same-claim-gc2-runtime-install-intent-v1','helper':r.ref(Path(r.__file__).resolve()),
     'plan':plan_min,'review':review_min,'operation':'install-gc2','helperClockWrites':0,'blocksProduced':0})
 put(opdir/'current-context.json',{'synthetic':'completed'});completed={'gc2Installation':{'stage':p_min['gc2Stage'],'operation':{'synthetic':'operation'}}}
 saved_context=r.current_context;saved_partial=r.partial_protected
 r.current_context=lambda item:completed
 def no_live(*a):raise AssertionError('completed recovery must not inspect or mutate live state')
 r.partial_protected=no_live
 reviewed_min={'before':before_min,'installation':{'files':[]},'launchPlan':{'checkpointName':'synthetic.json'}}
 try:check('completed_context_reuse_has_no_restart_or_install',lambda:equal(r.recovery_observation({},p_min,plan_min,review_min,reviewed_min)['state'],'completed'))
 finally:r.current_context=saved_context;r.partial_protected=saved_partial
 (opdir/'current-context.json').unlink();put(opdir/'starting.json',{'synthetic':'unreceipted launch intent'})
 r.partial_protected=lambda *a:([],{},{} )
 try:
  def unknown_launch():
   try:r.recovery_observation({},p_min,plan_min,review_min,reviewed_min)
   except RuntimeError as error:assert 'no verified pre-exec PID receipt' in str(error);return
   raise AssertionError('unreceipted launch did not hold')
  check('unknown_unreceipted_launch_holds_without_PID_guess',unknown_launch)
 finally:r.partial_protected=saved_partial
 # Publication guard: a failing typed reader cannot leave advertised PASS.
 out=root/'publish-refusal';out.mkdir();original=root/'operation-original';original.mkdir();put(original/'before.json',{})
 reviewed={'before':{'protected':{}},'launchPlan':{'launcher':{'path':'public','sha256':'0'*64},'runtimeRef':None},
           'installation':{'files':[]}}
 c={'protectedInputs':{},'candidate':{},'initialOwnerRecovery':{},'nodeBinary':{},'cliBinary':{},'topology':{},'sourceProvenance':{}}
 p={'context':{},'operationDirectory':str(original),'gc2Stage':{},'job':{},'seriesConfig':{}}
 after={'protected':{},'launch':{'startupRequirements':{},'stackSpec':{},'stackReceipt':{}},'nodes':[{'pendingTransactions':[]}]}
 saved_validate=r.validate_gc2_context;saved_files=u.validate_file_result
 u.validate_file_result=lambda *a:{'additions':{}}
 def fail_reader(*a):raise RuntimeError('SYNTHETIC typed reader refuses incomplete post-restart evidence')
 r.validate_gc2_context=fail_reader
 try:
  check('incomplete_post_restart_proof_prevents_PASS_publication',lambda:refuses(lambda:r.publish_gc2(c,p,{}, {},reviewed,after,[],{},out)))
  check('no_operation_or_current_context_after_reader_failure',lambda:equal(((out/'operation.json').exists(),(out/'current-context.json').exists()),(False,False)))
 finally:r.validate_gc2_context=saved_validate;u.validate_file_result=saved_files

report={'schema':'same-claim-gc2-runtime-offline-review-v1','status':'PASS','passed':len(checks),'checks':checks,
 'syntheticPublicEvidenceOnly':True,'temporaryDummyCustodyMetadataOnly':True,'nativeCalls':0,'liveRuntimeActions':0,
 'realKeyReads':0,'signatures':0,'submissions':0,'actualInstalledRuntimeVerified':False,'actualGc2SettlementVerified':False,
 'files':{name:digest(E/name) for name in ('native_gc2_runtime_install_v1.py','restart_same_claim_gc2_v1.py',
  'prepare_gc2_runtime_install_v1.py','prepare_gc2_empty_plan_v1.py','advance_same_claim_current_gc2_v1.py','advance_same_claim_workers_gc2_v1.py')}}
print(json.dumps(report,indent=2))
