#!/usr/bin/env python3
"""Full retained KEY06 graph fixtures plus current-preview transport boundaries.

All keys/signatures/receipts in this suite are explicitly synthetic public test
data.  Real codec and authority functions run; only native RPC/proof transport
is supplied by the fixture.  This does not establish any real KEY06 acceptance.
"""
from __future__ import annotations
import argparse,ast,copy,hashlib,importlib.util,io,json,os,socket,subprocess,tempfile,unittest
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import patch
B=Path(__file__).resolve().parent;MAIN=B/'native_key06_primary_authority_v2.py';WIRE=B/'native_worker_wire.py'
BASE=B/'native_key06_primary_authority_base_v1.py'
FIRST_PLANNER=B.parent/'key06_first_gen6_v2_01/prepare_native_key06_plan_v2.py'
DENIED=[]
def load(p,n):
 s=importlib.util.spec_from_file_location(n,p);m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def h(n,size=64):return bytes([n])*size
def deny(n):
 def fail(*a,**k):DENIED.append(n);raise AssertionError('external call forbidden: '+n)
 return fail

class Key06AuthorityTests(unittest.TestCase):
 def setUp(self):
  self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name).resolve()
  self.r=load(MAIN,'test_key06_authority');self.w=load(WIRE,'test_key06_wire');self.r.E=self.root/'E';self.r.E.mkdir()
  self.run=self.r.E/'series';self.run.mkdir();(self.run/'command-results').mkdir()
  self.head={'block':h(1).hex(),'parent':h(2).hex(),'blue':100,'daa':50,'genesis':h(3).hex(),
   'params':h(4,32).hex(),'schedule':h(5,32).hex(),'palwCommitment':h(6).hex(),'utxoCommitment':h(7).hex(),'parentStateRoot':h(6).hex()}
  self.assignment=h(20).hex();self.selected={'assignment':self.assignment,'seats':[{'seat':i,'operator':h(21+i).hex(),
   'bond':{'transactionId':h(30+i).hex(),'index':i}} for i in range(4)]}
  self.calendar={'epoch':5,'selectedSuccessor':self.selected};self.directory=self.run/'cohorts'/self.assignment;self.directory.mkdir(parents=True)
  self.runtime=self.write('runtime.json',{'explicitSyntheticRuntime':True})
  cli=self.raw('native-cli',b'synthetic executable reference; never executed');profile=self.write('profile.json',{'synthetic':True})
  self.holders=[{'node':i+1,'journal':str(self.root/f'holder-{i+1}')} for i in range(4)]
  self.owners=[{'node':i+1,'operatorId':h(21+i).hex(),'ownerKeyPath':str(self.root/f'private-{i+1}.seed'),
   'journal':str(self.root/f'owner-{i+1}')} for i in range(4)]
  self.cfg={'run':str(self.run),'genesis':self.head['genesis'],'runtimeContext':self.runtime,'cli':cli,'p2Profile':profile,
   'paidProfileArgs':['--synthetic-fixture'],'capacity':None,'holders':self.holders,'operatorOwners':self.owners}
  self.cfgref=self.write('cohort.json',self.cfg)
  manifest=self.write('source-manifest.json',self.r.NATIVE);self.candidate={'commit':self.r.COMMIT,'manifest':manifest}
  self.candidate_ref=self.write('candidate.json',self.candidate)
  self.scope={'source':self.head,'calendar':self.calendar,'cohortConfig':self.cfgref,'runtimeContext':self.runtime,'candidate':self.candidate_ref}
  self.scope_ref=self.write('scope.json',self.scope);self.producer=self.raw('prepare_native_key06_plan_v3.py',b'# synthetic producer fixture; semantics rechecked\n')
  key=h(80,2592);sig=b'\x4d'+self.w.u16(self.w.SIG+1)+bytes(self.w.SIG)+b'\x01'+b'\x4d'+self.w.u16(self.w.KEY)+key
  self.script='000076c440'+hashlib.blake2b(key,digest_size=64,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'
  self.coins=[self.coin(90+i,9000000) for i in range(4)];self.txs=[];self.terms=[];self.funding_seats=[];self.quote_rows=[]
  self.proposal=h(9,472).hex();self.tail_refs=[]
  for i,coin in enumerate(self.coins):
   tail=self.write(f'tail-{i}.json',{'transactions':[{'outputs':[self.coin(120+i,700000),coin]}]});self.tail_refs.append(tail)
   g={'coin':coin,'payerSeed':str(self.root/f'fee-private-{i}.seed'),'feeCap':5000000,'sourceEvidence':tail}
   self.funding_seats.append({'seat':i,'holderNode':i+1,'funding':g})
   grant={'point':coin['outpoint'],'output':{'value':9000000,'scriptPublicKey':self.script},'accepting_daa':10,
    'payer_seed':g['payerSeed'],'fee_cap':5000000}
   grant_ref=self.write(f'grant-{i}.json',grant);self.write_path(self.directory/f'seat-{i}-funding.json',grant)
   quote={'fundingOutpoint':coin['outpoint'],'signatures':0,'fundsCommitted':False,'feeCapSompi':5000000,'feeSompi':1000000,'changeSompi':8000000}
   terms={'pinnedBlock':self.head['block'],'assignment':self.assignment,'defaultSchedule':True,'splitTerms':'synthetic-retained-split',
    'proposalHex':self.proposal,'successorProposal':None,'bindingFunding':quote,'terms':{'assignment':self.assignment,'generation':6,'binding':'TB1KEY06','enrolled':True}}
   self.terms.append(terms);self.quote_rows.append({'seat':i,'holderNode':i+1,'grant':grant_ref,'fourPeers':[copy.deepcopy(terms) for _ in range(4)]})
   elected=self.selected['seats'][i]
   body=(bytes.fromhex(self.head['genesis'])+bytes.fromhex(self.assignment)+bytes.fromhex(elected['operator'])
    +bytes.fromhex(elected['bond']['transactionId'])+i.to_bytes(4,'little')+bytes([i]))
   body+=bytes(self.r.BODY-len(body));payload=b'TB1KEY06'+body+bytes.fromhex(self.proposal)
   payload+=bytes(self.r.PAYLOAD-len(payload))
   tx={'version':0,'inputs':[{'previousOutpoint':coin['outpoint'],'signatureScript':sig.hex(),'sequence':2**64-1,'sigOpCount':1}],
    'outputs':[{'value':8000000,'scriptPublicKey':self.script}],'lockTime':0,'subnetworkId':self.w.LIFECYCLE,'gas':0,
    'payload':payload.hex(),'mass':0,'id':'00'*64};tx['id']=self.w.transaction_id(tx);self.txs.append(tx)
   self.raw_path(self.directory/f'native-proposal-{i}.borsh',bytes.fromhex(self.proposal))
   self.raw_path(self.directory/f'seat-{i}-proofs.borsh',b'public synthetic proof file '+bytes([i]))
   self.write_path(self.directory/f'seat-{i}-key06-paid.json',{'genesis':self.head['genesis'],'pinned_block':self.head['block'],
    'source_parent':self.head['parent'],'transactions':[{k:v for k,v in tx.items() if k!='id'}]})
  fee_helper=self.raw('fee-helper.py',b'# public history fixture\n');tail_helper=self.raw('tail-helper.py',b'# quote history fixture\n')
  self.physical_plan={'kind':'cohort','number':6,'physicalCoinCount':61,'dependencies':[fee_helper]}
  self.physical_plan_ref=self.write('physical-plan.json',self.physical_plan)
  self.physical={'schema':'same-claim-physical-fee-coins-v1','plan':self.physical_plan_ref,'kind':'cohort','genesis':self.head['genesis'],'number':6,
   'coins':[{'coin':self.coin(140+i,700000)} for i in range(61)],'acceptedRounds':self.tail_refs,
   'unassignedPoolChanges':{'holder'+str(i+1):self.coins[i] for i in range(4)}}
  self.physical_ref=self.write('physical.json',self.physical)
  capture={'checkpoint':self.head,'clockSha256':'d'*64,'permitAbsent':True}
  before=self.write('before.json',capture);after=self.write('after.json',capture)
  self.review={'schema':'same-claim-native-key06-tail-fee-review-v1','helper':tail_helper,'feeCoordinator':fee_helper,
   'physical':self.physical_ref,'physicalPlan':self.physical_plan_ref,'cohortConfig':self.cfgref,'candidate':self.candidate_ref,
   'runtimeContext':self.runtime,'source':self.head,'calendar':self.calendar,'selectedSuccessor':self.selected,
   'before':before,'after':after,'quotes':self.quote_rows}
  self.review_ref=self.write('tail-review.json',self.review)
  self.ledger={'schema':'same-claim-key06-local-allocation-v1','review':self.review_ref,'physical':self.physical_ref,'source':self.head,
   'assignment':self.assignment,'generation':6,'privateBytesRecorded':False,'nativeFundsCommitted':False,
   'outpoints':[self.r.token(v['outpoint']) for v in self.coins]}
  self.ledger_ref=self.write('ledger.json',self.ledger)
  self.funding={'schema':'same-claim-native-key06-tail-funding-v1','genesis':self.head['genesis'],'assignment':self.assignment,
   'generation':6,'seats':self.funding_seats,'sourceEvidence':self.review_ref,'localAllocationLedger':self.ledger_ref}
  self.funding_ref=self.write('funding.json',self.funding)
  prepared=[dict(copy.deepcopy(v),successorProposal=str(self.directory/f'native-proposal-{i}.borsh')) for i,v in enumerate(self.terms)]
  self.preparation={'source':self.head,'calendar':self.calendar,'selection':self.selected,'reviews':prepared,'funding':self.funding_ref}
  self.prep_ref=self.write_path(self.directory/'review.json',self.preparation)
  self.commands=[]
  for i in range(4):
   proof=self.directory/f'seat-{i}-proofs.borsh';packet=self.directory/f'seat-{i}-key06-paid.json'
   common=['--pinned-block',self.head['block'],'--assignment',self.assignment,'--seat',str(i),'--split-terms','synthetic-retained-split',
    '--successor-proposal',str(self.directory/f'native-proposal-{i}.borsh'),'--funding',str(self.directory/f'seat-{i}-funding.json')]
   base=[cli['path'],'--network','devnet-1','--output','json','--rpc',f'127.0.0.1:{38130+i}',
    '--paid-devnet-profile','--synthetic-fixture','--gc2-isolated-profile',profile['path'],profile['sha256']]
   for role,extra,out in [('proof',['--custody',self.holders[i]['journal'],'--output-proofs',str(proof)],proof),
    ('owner',['--owner-seed',self.owners[i]['ownerKeyPath'],'--proofs-file',str(proof),'--owner-journal',self.owners[i]['journal'],'--output-packet',str(packet)],packet)]:
    op='prove-tb1-keys' if role=='proof' else 'bind-tb1-keys'
    self.commands.append({'name':f'key06-{role}-{i}','node':i+1,'argv':base+['mining',op,*common,*extra],
     'parent':self.head['block'],'background':False,'output':str(out)})
  for i in range(4):
   base=[cli['path'],'--network','devnet-1','--output','json','--rpc',f'127.0.0.1:{38130+i}',
    '--paid-devnet-profile','--synthetic-fixture','--gc2-isolated-profile',profile['path'],profile['sha256']]
   self.commands.append({'name':f'key06-submit-{i}','node':i+1,'argv':base+['mining','submit-paid-hex64','--packet',str(self.directory/f'seat-{i}-key06-paid.json')],
    'parent':None,'background':False})
  self.commands_ref=self.write_path(self.directory/'key06.commands.json',{'context':self.cfgref,'commands':self.commands})
  self.results=[];self.receipts=[];self.command_intents=[]
  for i,cmd in enumerate(self.commands):
   seat=i//2 if i<8 else i-8
   if i>=8:output={'transactionIds':[self.txs[seat]['id']]}
   elif i%2==0:output={'pinnedBlock':self.head['block'],'assignment':self.assignment,'seat':seat}
   else:output={'assignment':self.assignment,'seat':seat,'point':self.head['parent'],'fundingOutpoint':self.coins[seat]['outpoint'],
    'feeSompi':1000000,'transactionId':self.txs[seat]['id'],'transactions':[{k:v for k,v in self.txs[seat].items() if k!='id'}]}
   intent={'kind':'mutation-intent','command':self.commands_ref,'index':i,'argv':cmd['argv'],'node':cmd['node'],
    'expectedParent':cmd['parent'],'output':cmd.get('output'),'stdinSeedPath':None}
   iref=self.write(f'command-intent-{i}.json',intent);self.command_intents.append(intent)
   result={'state':'completed','exit':0,'privateBytesRecorded':False,'selectedAcceptanceVerified':False,'stdout':json.dumps(output),'intent':iref}
   if i<8:result['output']=self.r.ref(Path(cmd['output']))
   self.results.append(result);self.receipts.append(self.write_path(self.run/'command-results'/(self.commands_ref['sha256']+f'-{i:02d}.json'),result))
  self.public=[{'seat':i,'txid':tx['id'],'feeSompi':1000000,'signedPacket':self.r.ref(self.directory/f'seat-{i}-key06-paid.json'),
   'coin':self.coins[i],'commandResults':[self.receipts[2*i],self.receipts[2*i+1],self.receipts[8+i]],'transaction':tx} for i,tx in enumerate(self.txs)]
  self.pending={'schema':'same-claim-native-key06-pending-v1','helper':self.producer,'authorityVerifier':self.r.ref(MAIN),
   'workerScope':self.scope_ref,'candidate':self.candidate_ref,'source':self.head,'nativeSourcePins':self.r.NATIVE,
   'funding':self.funding_ref,'commands':self.commands_ref,'transactions':self.public}
  self.pending_ref=self.write('native-pending.json',self.pending)
  self.intents=[{'txid':v['txid'],'kind':'successor-key06','feeSompi':v['feeSompi'],'publicEvidence':[
   v['signedPacket'],self.pending_ref,self.funding_ref,self.review_ref,self.prep_ref,*v['commandResults']]} for v in self.public]
  self.ctx={'workerScope':self.scope,'candidate':self.candidate_ref,'candidateValue':self.candidate,'contextRef':self.runtime,'actualIncluded':{}}
  self.rows={};self.calls=[];self.proof_ref=self.write('parent-proof.json',{'explicitSyntheticNativeTransport':True})
  self.observed=self.observation();self.responses=None
 def raw(self,name,data):return self.raw_path(self.r.E/name,data)
 def raw_path(self,p,data):p.write_bytes(data);return self.r.ref(p)
 def write(self,name,value):return self.write_path(self.r.E/name,value)
 def write_path(self,p,value):p.write_text(json.dumps(value,sort_keys=True)+'\n');return self.r.ref(p)
 def coin(self,n,amount):return {'address':'synthetic-holder-public-address','outpoint':{'transactionId':h(n).hex(),'index':0},
  'utxoEntry':{'amount':amount,'scriptPublicKey':self.script,'blockDaaScore':10,'isCoinbase':False}}
 def observation(self):
  head={k:v for k,v in self.head.items() if k!='parentStateRoot'}
  pool={tx['id']:{k:v for k,v in tx.items() if k!='id'} for tx in self.txs}
  return {'checkpoint':head,'templateClocks':[{'blue':101,'daa':51} for _ in range(4)],'poolFees':{tx['id']:1000000 for tx in self.txs},
   'nodes':[{'pool':copy.deepcopy(pool),'template':{'isSynced':True,'block':{'header':{'palwStateRoot':h(8).hex(),
    'parentsByLevel':[[head['block']]],'blueScore':101,'daaScore':51}}}} for _ in range(4)]}
 def callbacks(self):
  def public(c,head):return {'rows':self.rows,'checkpoint':copy.deepcopy(head),'proofReference':self.proof_ref}
  def native(c,head,method,args):
   self.calls.append((copy.deepcopy(head),method,copy.deepcopy(args)))
   if self.responses is not None:return copy.deepcopy(self.responses)
   v={'point':head['block'],'candidateDaa':self.observed['templateClocks'][0]['daa'],
    'committedRoot':self.observed['nodes'][0]['template']['block']['header']['palwStateRoot']}
   return [{'available':True,'found':True,'nowDaa':head['daa'],'viewJson':json.dumps(v)} for _ in range(4)]
  return {'native_four':native,'public_rows':public}
 def verify(self,i=0):return self.r.verify(self.ctx,self.observed,self.txs[i],self.intents[i],self.w,self.callbacks())
 def pending_change(self,fn):
  fn(self.pending);self.pending_ref=self.write('native-pending.json',self.pending)
  for intent in self.intents:intent['publicEvidence'][1]=self.pending_ref
 def mutate_public_file(self,item,fn):
  v=json.loads(Path(item['path']).read_bytes());fn(v);Path(item['path']).write_text(json.dumps(v)+'\n')
 def preview_change(self,fn):
  self.responses=self.callbacks()['native_four'](self.ctx,self.observed['checkpoint'],'unused',{})
  for item in self.responses:
   v=json.loads(item['viewJson']);fn(v);item['viewJson']=json.dumps(v)
 def preparation_change(self,fn):
  fn(self.preparation);self.prep_ref=self.write_path(self.directory/'review.json',self.preparation)
  for intent in self.intents:intent['publicEvidence'][4]=self.prep_ref

 def test_complete_original_four_authority_and_current_preview(self):
  for i in range(4):
   value=self.verify(i);self.assertEqual(value['seat'],i);self.assertFalse(value['selectedAcceptanceVerified'])
   self.assertEqual(self.calls[-1][2],{'view':'tb1-key-binding-preview','key':f"{self.head['block']}/51/{self.txs[i]['payload']}"})
   self.assertNotEqual(value['nativeCommittedRoot'],self.head['palwCommitment'])
 def test_remaining_seats_use_same_payload_after_one_actual_acceptance(self):
  self.ctx['actualIncluded'][self.txs[0]['id']]=0
  for node in self.observed['nodes']:node['pool'].pop(self.txs[0]['id'])
  self.observed['checkpoint'].update(block=h(10).hex(),parent=self.head['block'],blue=101,daa=51)
  self.observed['templateClocks']=[{'blue':102,'daa':52} for _ in range(4)]
  for node in self.observed['nodes']:
   node['template']['block']['header'].update(parentsByLevel=[[h(10).hex()]],blueScore=102,daaScore=52)
  self.rows[b'TB1/common-role/keys/v1/'+bytes.fromhex(self.assignment)+b'\x00']=b'accepted other seat'
  result=self.verify(1);self.assertEqual(result['origin']['source'],self.head)
  self.assertTrue(result['nativeQuery']['key'].endswith(self.txs[1]['payload']))
 def test_retained_proposal_file_branch_can_report_null_output(self):
  self.preparation_change(lambda v:[row.update(successorProposal=None) for row in v['reviews']])
  self.verify()
 def test_native_proposal_output_metadata_rejects_different_path(self):
  self.preparation_change(lambda v:v['reviews'][0].update(successorProposal=str(self.directory/'wrong-proposal.borsh')))
  with self.assertRaisesRegex(RuntimeError,'output metadata'):self.verify()
 def test_native_proposal_output_field_is_required(self):
  self.preparation_change(lambda v:v['reviews'][0].pop('successorProposal'))
  with self.assertRaisesRegex(RuntimeError,'output metadata'):self.verify()
 def test_only_output_path_metadata_may_differ(self):
  self.preparation_change(lambda v:v['reviews'][0].update(unreviewedExtra=True))
  with self.assertRaisesRegex(RuntimeError,'terms/proposal changed'):self.verify()
 def test_already_accepted_packet_never_reauthorizes(self):
  self.ctx['actualIncluded'][self.txs[0]['id']]=0
  with self.assertRaisesRegex(RuntimeError,'already accepted'):self.verify()
 def test_actual_inclusion_context_is_mandatory(self):
  self.ctx.pop('actualIncluded')
  with self.assertRaises(RuntimeError):self.verify()
 def test_unknown_primary_kind_rejected(self):
  self.intents[0]['kind']='arbitrary-lifecycle'
  with self.assertRaisesRegex(RuntimeError,'typed KEY06'):self.verify()
 def test_wrong_payload_magic_changes_exact_transaction(self):
  self.txs[0]=copy.deepcopy(self.txs[0]);self.txs[0]['payload']='ff'+self.txs[0]['payload'][2:]
  with self.assertRaises(RuntimeError):self.verify()
 def test_changed_owner_signed_packet_is_rejected(self):
  self.mutate_public_file(self.public[0]['signedPacket'],lambda v:v.update(source_parent=h(11).hex()))
  with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.verify()
 def test_other_seat_packet_tamper_rejected_when_verifying_seat_zero(self):
  self.mutate_public_file(self.public[3]['signedPacket'],lambda v:v.update(pinned_block=h(11).hex()))
  with self.assertRaises(RuntimeError):self.verify()
 def test_exact_public_evidence_order_is_not_optional(self):
  e=self.intents[0]['publicEvidence'];e[5],e[6]=e[6],e[5]
  with self.assertRaisesRegex(RuntimeError,'evidence order'):self.verify()
 def test_missing_original_command_receipt_rejected(self):
  self.intents[0]['publicEvidence'].pop()
  with self.assertRaisesRegex(RuntimeError,'complete original'):self.verify()
 def test_status_booleans_do_not_substitute_authority(self):
  self.pending_change(lambda v:v.update(allFourExactPending=True,allFourNativeSignedBindingPreviews=True))
  self.observed['nodes'][2]['pool'].pop(self.txs[0]['id'])
  with self.assertRaisesRegex(RuntimeError,'four current'):self.verify()
 def test_wrong_authority_verifier_pin_rejected(self):
  self.pending_change(lambda v:v.update(authorityVerifier=self.producer))
  with self.assertRaisesRegex(RuntimeError,'exact independent verifier'):self.verify()
 def test_candidate_source_commit_must_match_native(self):
  self.ctx['candidateValue']=dict(self.candidate,commit='unreviewed')
  with self.assertRaisesRegex(RuntimeError,'candidate'):self.verify()
 def test_candidate_missing_preview_source_rejected(self):
  self.ctx['candidateValue']=dict(self.candidate,manifest=self.write('bad-manifest.json',{}))
  with self.assertRaisesRegex(RuntimeError,'source identity'):self.verify()
 def test_native_pending_definitions_cannot_be_relabelled(self):
  self.pending_change(lambda v:v.update(nativeSourcePins={}))
  with self.assertRaisesRegex(RuntimeError,'definitions'):self.verify()
 def test_different_runtime_context_rejected(self):
  self.ctx['contextRef']=self.write('different-runtime.json',{})
  with self.assertRaisesRegex(RuntimeError,'worker context'):self.verify()
 def test_pending_source_repin_rejected(self):
  self.pending_change(lambda v:v.update(source=dict(self.head,blue=101)))
  with self.assertRaisesRegex(RuntimeError,'worker context'):self.verify()
 def test_duplicate_json_fields_rejected(self):
  p=Path(self.pending_ref['path']);p.write_text('{"schema":"x","schema":"y"}')
  self.intents[0]['publicEvidence'][1]=self.r.ref(p)
  with self.assertRaisesRegex(RuntimeError,'duplicate'):self.verify()
 def test_boolean_fee_not_integer(self):
  self.intents[0]['feeSompi']=True
  with self.assertRaisesRegex(RuntimeError,'unsigned integer'):self.verify()
 def test_current_fee_change_rejected(self):
  self.observed['poolFees'][self.txs[0]['id']]=999999
  with self.assertRaisesRegex(RuntimeError,'four current'):self.verify()
 def test_current_fee_boolean_rejected(self):
  self.observed['poolFees'][self.txs[0]['id']]=True
  with self.assertRaises(RuntimeError):self.verify()
 def test_current_pool_body_change_rejected(self):
  self.observed['nodes'][3]['pool'][self.txs[0]['id']]['mass']=1
  with self.assertRaisesRegex(RuntimeError,'four current'):self.verify()
 def test_missing_current_fourth_peer_rejected(self):
  self.observed['nodes'].pop()
  with self.assertRaises(RuntimeError):self.verify()
 def test_current_clock_disagreement_rejected(self):
  self.observed['templateClocks'][1]['daa']=52
  with self.assertRaisesRegex(RuntimeError,'candidate clocks differ'):self.verify()
 def test_current_clock_boolean_rejected(self):
  self.observed['templateClocks'][1]['daa']=True
  with self.assertRaisesRegex(RuntimeError,'unsigned integer'):self.verify()
 def test_current_template_parent_rejected(self):
  self.observed['nodes'][1]['template']['block']['header']['parentsByLevel']=[[h(12).hex()]]
  with self.assertRaisesRegex(RuntimeError,'template parent'):self.verify()
 def test_current_template_root_disagreement_rejected(self):
  self.observed['nodes'][1]['template']['block']['header']['palwStateRoot']=h(12).hex()
  with self.assertRaisesRegex(RuntimeError,'template roots'):self.verify()
 def test_native_synced_numeric_rejected(self):
  self.observed['nodes'][1]['template']['isSynced']=1
  with self.assertRaisesRegex(RuntimeError,'template parent'):self.verify()
 def test_current_checkpoint_unknown_alias_rejected(self):
  self.observed['checkpoint']['parentStateRoot']=self.head['palwCommitment']
  with self.assertRaisesRegex(RuntimeError,'checkpoint schema'):self.verify()
 def test_already_selected_seat_rejected(self):
  self.rows[b'TB1/common-role/keys/v1/'+bytes.fromhex(self.assignment)+b'\x00']=b'actual selected'
  with self.assertRaisesRegex(RuntimeError,'already selected'):self.verify()
 def test_already_consented_seat_rejected(self):
  self.rows[b'TB1SCN01'+bytes.fromhex(self.assignment)+b'\x00']=b'actual selected'
  with self.assertRaisesRegex(RuntimeError,'already selected'):self.verify()
 def test_supplier_reserved_input_rejected(self):
  p=self.coins[0]['outpoint'];self.rows[b'G14SOWN2'+bytes.fromhex(p['transactionId'])+p['index'].to_bytes(4,'big')]=b'protected'
  with self.assertRaisesRegex(RuntimeError,'supplier-reserved'):self.verify()
 def test_preview_unavailable_rejected(self):
  self.responses=[{'available':False,'found':True,'nowDaa':50,'viewJson':'{}'}]*4
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_not_found_rejected(self):
  self.responses=[{'available':True,'found':False,'nowDaa':50,'viewJson':'{}'}]*4
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_numeric_flags_rejected(self):
  self.responses=[{'available':1,'found':True,'nowDaa':50,'viewJson':'{}'}]*4
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_wrong_parent_rejected(self):
  self.preview_change(lambda v:v.update(point=self.head['parent']))
  with self.assertRaisesRegex(RuntimeError,'preview parent'):self.verify()
 def test_preview_selected_daa_is_not_candidate_daa(self):
  self.preview_change(lambda v:v.update(candidateDaa=50))
  with self.assertRaisesRegex(RuntimeError,'preview parent'):self.verify()
 def test_preview_boolean_daa_rejected(self):
  self.preview_change(lambda v:v.update(candidateDaa=True))
  with self.assertRaisesRegex(RuntimeError,'preview parent'):self.verify()
 def test_preview_now_daa_is_selected_parent_not_candidate(self):
  self.responses=self.callbacks()['native_four'](self.ctx,self.observed['checkpoint'],'unused',{})
  for row in self.responses:row['nowDaa']=51
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_now_daa_boolean_rejected(self):
  self.responses=self.callbacks()['native_four'](self.ctx,self.observed['checkpoint'],'unused',{})
  for row in self.responses:row['nowDaa']=True
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_unknown_response_fields_rejected(self):
  self.responses=self.callbacks()['native_four'](self.ctx,self.observed['checkpoint'],'unused',{})
  for row in self.responses:row['admission']=True
  with self.assertRaisesRegex(RuntimeError,'preview rejected'):self.verify()
 def test_preview_unknown_view_fields_rejected(self):
  self.preview_change(lambda v:v.update(admission=True))
  with self.assertRaisesRegex(RuntimeError,'preview parent'):self.verify()
 def test_preview_parent_state_root_is_not_candidate_root(self):
  self.preview_change(lambda v:v.update(committedRoot=self.head['palwCommitment']))
  with self.assertRaisesRegex(RuntimeError,'preview parent'):self.verify()
 def test_preview_three_replies_rejected(self):
  self.responses=[{'available':True,'found':True,'nowDaa':50,'viewJson':'{}'}]*3
  with self.assertRaisesRegex(RuntimeError,'four exact'):self.verify()
 def test_preview_fourth_reply_mismatch_rejected(self):
  self.responses=self.callbacks()['native_four'](self.ctx,self.observed['checkpoint'],'unused',{})
  self.responses[3]['found']=False
  with self.assertRaisesRegex(RuntimeError,'four exact'):self.verify()
 def test_preview_duplicate_view_json_fields_rejected(self):
  self.responses=[{'available':True,'found':True,'nowDaa':50,'viewJson':'{"point":1,"point":2}'}]*4
  with self.assertRaisesRegex(RuntimeError,'duplicate'):self.verify()
 def test_native_callbacks_use_read_only_preview_only(self):
  self.verify();self.assertEqual(len(self.calls),1);self.assertEqual(self.calls[0][1],'getPalwFenceSchedule')
 def test_private_seed_paths_not_opened(self):
  self.verify()
  self.assertTrue(all(not Path(x['ownerKeyPath']).exists() for x in self.owners))
  self.assertTrue(all(not Path(x['funding']['payerSeed']).exists() for x in self.funding_seats))
 def test_changed_grant_detected_before_any_native_call(self):
  self.mutate_public_file(self.r.ref(self.directory/'seat-0-funding.json'),lambda v:v.update(fee_cap=6000000))
  with self.assertRaisesRegex(RuntimeError,'grant changes'):self.verify()
  self.assertEqual(self.calls,[])
 def test_retained_proposal_bytes_are_not_reprepared(self):
  (self.directory/'native-proposal-2.borsh').write_bytes(b'new proposal')
  with self.assertRaisesRegex(RuntimeError,'proposal differs'):self.verify()
 def test_owner_intent_tamper_is_rejected(self):
  self.mutate_public_file(self.results[1]['intent'],lambda v:v.update(expectedParent=h(19).hex()))
  with self.assertRaises(RuntimeError):self.verify()
 def test_uncompleted_command_is_not_proof(self):
  path=Path(self.receipts[1]['path']);result=copy.deepcopy(self.results[1]);result['state']='running';path.write_text(json.dumps(result))
  self.pending['transactions'][0]['commandResults'][1]=self.r.ref(path)
  self.intents[0]['publicEvidence'][6]=self.r.ref(path);self.pending_change(lambda v:None)
  with self.assertRaisesRegex(RuntimeError,'completed command'):self.verify()
 def test_native_command_exit_boolean_is_not_zero(self):
  path=Path(self.receipts[1]['path']);result=copy.deepcopy(self.results[1]);result['exit']=False;path.write_text(json.dumps(result))
  self.pending['transactions'][0]['commandResults'][1]=self.r.ref(path)
  self.intents[0]['publicEvidence'][6]=self.r.ref(path);self.pending_change(lambda v:None)
  with self.assertRaisesRegex(RuntimeError,'completed command'):self.verify()
 def test_normal_native_cli_file_can_exceed_json_limit(self):
  p=self.r.E/'larger-public-cli';p.write_bytes(b'x'*(17<<20));self.assertEqual(self.r.checked(self.r.ref(p)),p)
  with self.assertRaisesRegex(RuntimeError,'bounded public JSON'):self.r.read(self.r.ref(p))

 def use_first_pair(self):
  producer=self.raw('prepare_native_key06_plan_v2.py',FIRST_PLANNER.read_bytes())
  authority=self.raw('native_key06_primary_authority_v1.py',BASE.read_bytes())
  self.pending_change(lambda v:v.update(helper=producer,authorityVerifier=authority))
  return producer,authority
 def test_first_exact_pair_runs_complete_original_four_without_relabelling(self):
  producer,authority=self.use_first_pair();before={p:self.r.sha(p) for p in (producer['path'],authority['path'],self.pending_ref['path'])}
  for i in range(4):
   proof=self.verify(i);self.assertEqual(proof['verifier'],self.r.ref(MAIN))
   original=self.r.read(proof['origin']['pending'])
   self.assertEqual(original['helper'],producer);self.assertEqual(original['authorityVerifier'],authority)
   self.assertFalse(proof['selectedAcceptanceVerified'])
  self.assertEqual(len(self.calls),4)
  self.assertEqual(before,{p:self.r.sha(p) for p in before})
 def test_first_producer_changed_bytes_even_with_fresh_ref_are_rejected(self):
  producer,authority=self.use_first_pair();path=Path(producer['path']);path.write_bytes(path.read_bytes()+b'\n# different producer\n')
  self.pending_change(lambda v:v.update(helper=self.r.ref(path)))
  with self.assertRaisesRegex(RuntimeError,'exact planner and original'):self.verify()
 def test_first_original_authority_file_tamper_rejected(self):
  producer,authority=self.use_first_pair();path=Path(authority['path']);path.write_bytes(path.read_bytes()+b'\n')
  with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.verify()
 def test_first_authority_updated_digest_is_not_the_original_owner(self):
  producer,authority=self.use_first_pair();path=Path(authority['path']);path.write_bytes(path.read_bytes()+b'\n')
  self.pending_change(lambda v:v.update(authorityVerifier=self.r.ref(path)))
  with self.assertRaisesRegex(RuntimeError,'exact planner and original'):self.verify()
 def test_first_authority_cannot_be_relabelled_current_v2(self):
  self.use_first_pair();self.pending_change(lambda v:v.update(authorityVerifier=self.r.ref(MAIN)))
  with self.assertRaisesRegex(RuntimeError,'exact planner and original'):self.verify()
 def test_first_same_bytes_different_producer_path_rejected(self):
  producer,authority=self.use_first_pair();other=self.raw('unknown-planner.py',FIRST_PLANNER.read_bytes())
  self.pending_change(lambda v:v.update(helper=other))
  with self.assertRaisesRegex(RuntimeError,'unreviewed KEY06 evidence producer path'):self.verify()
 def test_first_same_authority_bytes_different_path_rejected(self):
  producer,authority=self.use_first_pair();other=self.raw('copy-of-original.py',BASE.read_bytes())
  self.pending_change(lambda v:v.update(authorityVerifier=other))
  with self.assertRaisesRegex(RuntimeError,'exact planner and original'):self.verify()
 def test_first_missing_original_authority_is_rejected(self):
  producer,authority=self.use_first_pair();Path(authority['path']).unlink()
  with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.verify()
 def test_new_v3_proof_cannot_inherit_original_v1_owner(self):
  original=self.raw('native_key06_primary_authority_v1.py',BASE.read_bytes())
  self.pending_change(lambda v:v.update(authorityVerifier=original))
  with self.assertRaisesRegex(RuntimeError,'exact independent verifier'):self.verify()
 def test_new_v3_exact_owner_is_required_even_for_same_bytes_copy(self):
  other=self.raw('copy-of-current-v2.py',MAIN.read_bytes())
  self.pending_change(lambda v:v.update(authorityVerifier=other))
  with self.assertRaisesRegex(RuntimeError,'exact independent verifier'):self.verify()
 def test_new_v3_producer_digest_change_is_rejected(self):
  Path(self.producer['path']).write_bytes(b'# changed after reference\n')
  with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.verify()
 def test_unknown_new_producer_cannot_select_current_owner(self):
  other=self.raw('prepare_native_key06_plan_v4.py',b'# unreviewed public producer fixture\n')
  self.pending_change(lambda v:v.update(helper=other))
  with self.assertRaisesRegex(RuntimeError,'unreviewed KEY06 evidence producer path'):self.verify()
 def test_original_v1_planner_is_not_a_new_authority_path(self):
  other=self.raw('prepare_native_key06_plan_v1.py',b'# original path is deliberately unsupported here\n')
  self.pending_change(lambda v:v.update(helper=other))
  with self.assertRaisesRegex(RuntimeError,'unreviewed KEY06 evidence producer path'):self.verify()
 def test_producer_reference_rejects_status_or_extra_fields(self):
  self.pending_change(lambda v:v.update(helper=dict(self.producer,status='PASS')))
  with self.assertRaisesRegex(RuntimeError,'exact immutable public reference'):self.verify()
 def test_boolean_authority_is_not_proof(self):
  self.pending_change(lambda v:v.update(authorityVerifier=True))
  with self.assertRaisesRegex(RuntimeError,'exact independent verifier'):self.verify()
 def test_producer_symlink_is_not_a_canonical_owner(self):
  source=Path(self.producer['path']);raw=source.read_bytes();source.unlink()
  other=self.raw('producer-target.py',raw);source.symlink_to(other['path'])
  self.pending_change(lambda v:v.update(helper={'path':str(source),'sha256':self.r.sha(source)}))
  with self.assertRaisesRegex(RuntimeError,'changed/noncanonical'):self.verify()
 def test_schema_is_required_before_selecting_a_pair(self):
  self.pending_change(lambda v:v.update(schema='unknown'))
  with self.assertRaisesRegex(RuntimeError,'exact independent verifier'):self.verify()
 def test_first_pair_still_requires_all_original_command_receipts(self):
  self.use_first_pair();Path(self.receipts[7]['path']).unlink()
  with self.assertRaises((RuntimeError,FileNotFoundError)):self.verify()
 def test_first_pair_still_rechecks_actual_current_native_preview(self):
  self.use_first_pair();self.preview_change(lambda v:v.update(committedRoot=h(99).hex()))
  with self.assertRaisesRegex(RuntimeError,'parent/candidate/root differs'):self.verify()
 def test_first_pair_still_rejects_already_selected_seat(self):
  self.use_first_pair();self.ctx['actualIncluded'][self.txs[0]['id']]=0
  with self.assertRaisesRegex(RuntimeError,'already accepted'):self.verify()

class SourceContractTests(unittest.TestCase):
 def test_only_owner_dispatch_changes_original_authority_functions(self):
  before={n.name:n for n in ast.parse(BASE.read_text()).body if isinstance(n,ast.FunctionDef)}
  after={n.name:n for n in ast.parse(MAIN.read_text()).body if isinstance(n,ast.FunctionDef)}
  self.assertEqual(set(after)-set(before),{'producer_authority'})
  original=before['retained'];replacement=after['retained']
  # The exact original four statements are replaced by the one typed call.
  i=next(i for i,n in enumerate(original.body) if isinstance(n,ast.Expr) and isinstance(n.value,ast.Call)
   and any(isinstance(v,ast.Constant) and v.value=='pending authority must name this exact independent verifier' for v in n.value.args))
  old_gate=copy.deepcopy(original.body[i:i+3]);self.assertEqual(len(old_gate),3)
  j=next(i for i,n in enumerate(replacement.body) if isinstance(n,ast.Expr) and isinstance(n.value,ast.Call)
   and isinstance(n.value.func,ast.Name) and n.value.func.id=='producer_authority')
  replacement.body[j:j+1]=old_gate
  for name in before:self.assertEqual(ast.dump(before[name],include_attributes=False),ast.dump(after[name],include_attributes=False),name)
 def test_fixed_pair_bytes_and_native_definitions_are_unchanged(self):
  m=load(MAIN,'pair_source_constants');old=load(BASE,'pair_source_original')
  self.assertEqual(m.FIRST_PLANNER_SHA,sha(FIRST_PLANNER));self.assertEqual(m.FIRST_AUTHORITY_SHA,sha(BASE))
  self.assertEqual(m.NATIVE,old.NATIVE);self.assertEqual(m.COMMIT,old.COMMIT)
  self.assertEqual((m.BODY,m.PROPOSAL,m.PAYLOAD,m.CAP),(old.BODY,old.PROPOSAL,old.PAYLOAD,old.CAP))
 def test_no_operational_dependency_cycle_or_new_import(self):
  tree=ast.parse(MAIN.read_text());before=ast.parse(BASE.read_text())
  self.assertEqual([ast.dump(n) for n in tree.body if isinstance(n,(ast.Import,ast.ImportFrom))],
   [ast.dump(n) for n in before.body if isinstance(n,(ast.Import,ast.ImportFrom))])
  m=load(MAIN,'pair_no_pending');self.assertNotIn('PENDING',MAIN.read_text())
  helper=next(n for n in tree.body if isinstance(n,ast.FunctionDef) and n.name=='producer_authority')
  calls={n.func.id for n in ast.walk(helper) if isinstance(n,ast.Call) and isinstance(n.func,ast.Name)}
  self.assertEqual(calls,{'need','checked','str','ref','Path'})

def main():
 p=argparse.ArgumentParser();p.add_argument('--out',type=Path,required=True);a=p.parse_args();need=lambda x:None
 paths=[MAIN,BASE,FIRST_PLANNER,WIRE,Path(__file__).resolve()];before={str(p):sha(p) for p in paths};stream=io.StringIO()
 with ExitStack() as stack:
  for obj,name in [(subprocess,'Popen'),(subprocess,'run'),(socket,'socket'),(socket,'create_connection'),(os,'system'),(os,'posix_spawn'),(os,'posix_spawnp')]:
   if hasattr(obj,name):stack.enter_context(patch.object(obj,name,deny(name)))
  suite=unittest.TestSuite([unittest.defaultTestLoader.loadTestsFromTestCase(Key06AuthorityTests),unittest.defaultTestLoader.loadTestsFromTestCase(SourceContractTests)]);result=unittest.TextTestRunner(stream=stream,verbosity=2).run(suite)
 after={str(p):sha(p) for p in paths};report={'schema':'native-key06-primary-authority-v2-offline-boundaries-v1','tests':result.testsRun,
  'failures':len(result.failures),'errors':len(result.errors),'skipped':len(result.skipped),'success':result.wasSuccessful(),
  'pinsBefore':before,'pinsAfter':after,'forbiddenCalls':DENIED,'nativeCalls':0,'signaturesCreated':0,'transactionsSubmitted':0,
  'clockWrites':0,'actualKey06AcceptanceClaimed':False,'fixtureScope':'synthetic public full retained command/funding/packet graph; real codec+authority; native transport only adapted',
  'log':stream.getvalue()}
 with a.out.open('x') as f:json.dump(report,f,indent=2,sort_keys=True);f.write('\n')
 print(json.dumps({k:v for k,v in report.items() if k!='log'},indent=2));print(stream.getvalue())
 raise SystemExit(0 if result.wasSuccessful() and before==after and not DENIED else 1)
if __name__=='__main__':main()
