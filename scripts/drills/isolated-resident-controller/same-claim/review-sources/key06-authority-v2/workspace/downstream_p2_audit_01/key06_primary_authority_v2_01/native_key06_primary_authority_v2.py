#!/opt/homebrew/bin/python3
"""Read-only authority replay for the four retained native TB1KEY06 primaries.

The worker pins this module.  No future planner, pacer or fee helper is imported:
the original command, funding and packet evidence is checked again, followed by
the native full-payload preview at the actual current parent and candidate DAA.
Metadata saying PASS/pending is never signature, admission or acceptance proof.
No keys, signing, submission, process control, clocks or file writes are used.
"""
from __future__ import annotations
import copy, hashlib, json
from pathlib import Path

E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
COMMIT='a614342e3e1f9f6b894407ab6ae8c76de5f4040a'
BODY=3045; PROPOSAL=472; PAYLOAD=34436; CAP=5000000
NATIVE={
 'consensus/core/src/palw_tb1/common_keys.rs':'16ff09e607245607f4a6c1b388c3a14fd09ce22254dab6deca04c79cad3e5ddb',
 'consensus/core/src/palw_tb1/split_contract/default_schedule.rs':'d85accd7f8d798ad829cd6fc3c81424fab9f902b68fa7b757fb2d78b13797368',
 'misaka/apps/cli/src/paid_hex64.rs':'854dad696e1d607d723c6d694b57834cc8c0fee7bf597d9be9cd42b21b44e134',
 'misaka/apps/cli/src/paid_submission.rs':'5f507daa19facc62cae4f43182644cbf0e00e434ec233d73bee2873af8562941',
 'consensus/src/consensus/mod.rs':'4816399bb2013e1cc5058eb8ebbe18f5f8ad2ade114157d3cb20bf0bea3e91bd',
 'consensus/src/pipeline/virtual_processor/private_tb1_close.rs':'0eb427a07ae0ea0f632d04436710fafc839bc53d64e5a42ac04aca913a9d8c84',
 'rpc/service/src/service.rs':'cbb20f0846f018cd757b85d3a88424da45061b8f0037d1238a601e45b05448c1'}
FIRST_PLANNER_SHA='39ec0762a14f815344587ab15c6b04d99aa457eb3b2832474554bde44b5b182b'
FIRST_AUTHORITY_SHA='98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0'
CHECKPOINT9={'block','blue','daa','parent','genesis','params','schedule','palwCommitment','utxoCommitment'}

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(type(v) is dict and set(v)=={'path','sha256'},'exact immutable public reference required')
 p=Path(v['path']);need(p.is_absolute() and p.is_file() and not p.is_symlink()
  and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical public evidence')
 return p
def pairs(rows):
 d={}
 for k,v in rows:need(k not in d,'duplicate JSON field');d[k]=v
 return d
def decode(raw):return json.loads(raw,object_pairs_hook=pairs,parse_constant=lambda _:need(False,'nonfinite JSON'))
def read(item):
 p=checked(item);need(p.stat().st_size<=16<<20,'bounded public JSON evidence required');return decode(p.read_bytes())
def same(a,b):return json.dumps(a,sort_keys=True,separators=(',',':'))==json.dumps(b,sort_keys=True,separators=(',',':'))
def integer(v,bits=64):need(type(v) is int and 0<=v<1<<bits,'unsigned integer required');return v
def token(v):return v['transactionId']+':'+str(v['index'])
def checkpoint(v,w,*,alias=False):
 need(type(v) is dict and set(v)==CHECKPOINT9|({'parentStateRoot'} if alias else set()),'exact native checkpoint schema required')
 for k in ('blue','daa'):integer(v[k])
 for k in ('block','parent','genesis','palwCommitment','utxoCommitment'):w.hexbytes(v[k],64)
 for k in ('params','schedule'):w.hexbytes(v[k],32)
 if alias:need(v['parentStateRoot']==v['palwCommitment'],'parent-state alias differs')
 return v
def validate_source(candidate,w):
 need(candidate['commit']==COMMIT,'unreviewed KEY06 native candidate')
 manifest=read(candidate['manifest']);need(all(manifest.get(k)==v for k,v in NATIVE.items()),'KEY06 native source identity differs')
 return {'commit':COMMIT,'definitions':copy.deepcopy(NATIVE),'nativeSignatureVerificationRequired':True}

def cli_argv(cfg,node):
 need(type(node) is int and node in range(1,5),'actual retained holder/owner node required')
 cli=checked(cfg['cli']);profile=checked(cfg['p2Profile'])
 result=[str(cli),'--network','devnet-1','--output','json','--rpc',f'127.0.0.1:{38129+node}',
  '--paid-devnet-profile',*cfg['paidProfileArgs'],'--gc2-isolated-profile',str(profile),cfg['p2Profile']['sha256']]
 if cfg.get('capacity'):
  capacity=checked(cfg['capacity']);result+=['--gc2-capacity',str(capacity),cfg['capacity']['sha256']]
 return result
def grant(coin,funding):
 u=coin['utxoEntry'];return {'point':coin['outpoint'],'output':{'value':u['amount'],'scriptPublicKey':u['scriptPublicKey']},
  'accepting_daa':u['blockDaaScore'],'payer_seed':funding['payerSeed'],'fee_cap':funding['feeCap']}
def command_output(result):
 need(result['state']=='completed' and type(result['exit']) is int and result['exit']==0
  and result['privateBytesRecorded'] is False and result['selectedAcceptanceVerified'] is False,'actual completed command receipt required')
 need(type(result['stdout']) is str,'exact native JSON stdout required');return decode(result['stdout'])

def replay_commands(cfg,config_ref,root,commands_ref,document,head,selected,funding,preparation):
 directory=root/'cohorts'/selected['assignment']
 need(checked(commands_ref)==directory/'key06.commands.json' and set(document)=={'context','commands'}
  and document['context']==config_ref and len(document['commands'])==12,'exact original twelve-command KEY06 manifest required')
 owners=cfg['operatorOwners'];need(len({v['operatorId'] for v in owners})==len(owners),'duplicate retained owner mapping')
 expected=[];outputs=[];receipts=[]
 for seat in range(4):
  row=funding['seats'][seat];node=row['holderNode'];integer(node,8)
  holders=[v for v in cfg['holders'] if v['node']==node];elected=selected['seats'][seat]
  matches=[v for v in owners if v['operatorId']==elected['operator']]
  need(len(holders)==len(matches)==1,'actual retained holder/selected operator owner mapping missing')
  holder,owner=holders[0],matches[0];terms=preparation['reviews'][seat]
  fee=directory/f'seat-{seat}-funding.json';proof=directory/f'seat-{seat}-proofs.borsh'
  packet=directory/f'seat-{seat}-key06-paid.json';proposal=directory/f'native-proposal-{seat}.borsh'
  need(same(read(ref(fee)),grant(row['funding']['coin'],row['funding'])),'native grant changes allocated coin/cap/payer path')
  need(checked(ref(proposal)).read_bytes().hex()==terms['proposalHex'],'retained native successor proposal differs')
  common=['--pinned-block',head['block'],'--assignment',selected['assignment'],'--seat',str(seat),
   '--split-terms',terms['splitTerms'],'--successor-proposal',str(proposal),'--funding',str(fee)]
  for role,n,args,out in (
   ('proof',node,['mining','prove-tb1-keys',*common,'--custody',holder['journal'],'--output-proofs',str(proof)],proof),
   ('owner',owner['node'],['mining','bind-tb1-keys',*common,'--owner-seed',owner['ownerKeyPath'],
    '--proofs-file',str(proof),'--owner-journal',owner['journal'],'--output-packet',str(packet)],packet)):
   expected.append({'name':f'key06-{role}-{seat}','node':n,'argv':cli_argv(cfg,n)+args,
    'parent':head['block'],'background':False,'output':str(out)})
 for seat in range(4):
  n=funding['seats'][seat]['holderNode'];packet=directory/f'seat-{seat}-key06-paid.json'
  expected.append({'name':f'key06-submit-{seat}','node':n,'argv':cli_argv(cfg,n)+['mining','submit-paid-hex64','--packet',str(packet)],
   'parent':None,'background':False})
 need(same(document['commands'],expected),'KEY06 command argv/output/owner/parent differs from original preparation')
 for i,cmd in enumerate(expected):
  rref=ref(root/'command-results'/(commands_ref['sha256']+f'-{i:02d}.json'));result=read(rref);intent=read(result['intent'])
  need(intent['kind']=='mutation-intent' and intent['command']==commands_ref and type(intent['index']) is int and intent['index']==i
   and same(intent['argv'],cmd['argv']) and type(intent['node']) is int and intent['node']==cmd['node']
   and intent['expectedParent']==cmd['parent'] and intent['output']==cmd.get('output') and intent['stdinSeedPath'] is None,
   'actual command intent differs from the exact retained manifest')
  if i<8:need(result['output']==ref(Path(cmd['output'])),'native proof/owner output changed after execution')
  receipts.append(rref);outputs.append(command_output(result))
 return receipts,outputs

def producer_authority(pending):
 """Keep the first proof's original owner; type new v3 proofs separately.

 The v3 producer pins this verifier, so pinning the v3 digest here would be a
 circular file hash. Its canonical immutable reference and the entire retained
 command/funding/signed-packet graph are still checked; no producer is executed.
 """
 need(pending['schema']=='same-claim-native-key06-pending-v1',
  'pending authority must name this exact independent verifier')
 producer=checked(pending['helper'])
 if producer==E/'prepare_native_key06_plan_v2.py':
  original={'path':str(E/'native_key06_primary_authority_v1.py'),'sha256':FIRST_AUTHORITY_SHA}
  need(pending['helper']=={'path':str(producer),'sha256':FIRST_PLANNER_SHA}
   and pending['authorityVerifier']==original,
   'first KEY06 proof must retain its exact planner and original independent verifier')
  checked(original)
 else:
  need(producer==E/'prepare_native_key06_plan_v3.py','unreviewed KEY06 evidence producer path')
  need(pending['authorityVerifier']==ref(Path(__file__).resolve()),
   'pending authority must name this exact independent verifier')

def retained(c,intent,w):
 need(type(intent) is dict and set(intent)=={'txid','kind','feeSompi','publicEvidence'}
  and intent['kind']=='successor-key06','only exact typed KEY06 primary is accepted')
 w.hexbytes(intent['txid'],64);integer(intent['feeSompi']);evidence=intent['publicEvidence']
 need(type(evidence) is list and len(evidence)==8,'complete original KEY06 public evidence array required')
 for item in evidence:checked(item)
 pending=read(evidence[1]);scope=c['workerScope'];scope_ref=pending['workerScope']
 producer_authority(pending)
 need(same(read(scope_ref),scope) and pending['candidate']==c['candidate'] and pending['source']==scope['source']
  and scope['runtimeContext']==c['contextRef'],'pending proof belongs to another actual worker context')
 validate_source(c['candidateValue'],w)
 need(pending['nativeSourcePins']==NATIVE,'pending native definitions differ')
 head=checkpoint(pending['source'],w,alias=True);config_ref=scope['cohortConfig'];cfg=read(config_ref)
 need(cfg['runtimeContext']==c['contextRef'] and cfg['genesis']==head['genesis'],'cohort config/runtime/genesis differs')
 root=Path(cfg['run']);need(root.is_absolute() and root.resolve(strict=True)==root and root.is_relative_to(E),'noncanonical original run')
 funding_ref=pending['funding'];need(evidence[2]==funding_ref,'funding evidence order/reference differs')
 funding=read(funding_ref);review=read(funding['sourceEvidence']);ledger=read(funding['localAllocationLedger'])
 selected=scope['calendar'].get('selectedSuccessor');need(type(selected) is dict,'actual selected ROLE successor required')
 need(funding['schema']=='same-claim-native-key06-tail-funding-v1' and funding['genesis']==head['genesis']
  and funding['assignment']==selected['assignment'] and type(funding['generation']) is int
  and funding['generation']==scope['calendar']['epoch']+1,'tail grants change native successor generation')
 need(review['schema']=='same-claim-native-key06-tail-fee-review-v1' and review['cohortConfig']==config_ref
  and review['candidate']==c['candidate'] and review['runtimeContext']==c['contextRef']
  and review['source']==head and review['calendar']==scope['calendar'] and review['selectedSuccessor']==selected,
  'funding review is not the actual same-source successor review')
 checked(review['helper']);checked(review['feeCoordinator']);physical=read(review['physical']);physical_plan=read(review['physicalPlan'])
 need(physical['schema']=='same-claim-physical-fee-coins-v1' and physical['plan']==review['physicalPlan']
  and physical['kind']=='cohort' and physical['genesis']==head['genesis'] and type(physical['number']) is int
  and physical['number']==funding['generation'] and len(physical['coins'])==61
  and set(physical['unassignedPoolChanges'])=={'holder1','holder2','holder3','holder4'},'actual complete cohort physical-tail provenance required')
 need(physical_plan['kind']=='cohort' and type(physical_plan['number']) is int and physical_plan['number']==funding['generation']
  and type(physical_plan['physicalCoinCount']) is int and physical_plan['physicalCoinCount']==61
  and review['feeCoordinator'] in physical_plan['dependencies'],'tail plan differs from its actual physical producer')
 leaves={token(v['coin']['outpoint']) for v in physical['coins']}
 need(len(leaves)==61 and len(physical['acceptedRounds'])==len({str(v) for v in physical['acceptedRounds']}),'physical allocation repeats a leaf/accepted round')
 for item in physical['acceptedRounds']:checked(item)
 before=read(review['before']);after=read(review['after'])
 need(before['checkpoint']==after['checkpoint']==head and before['clockSha256']==after['clockSha256']
  and before['permitAbsent'] is True and after['permitAbsent'] is True,'native tail quote source moved')
 need(ledger['schema']=='same-claim-key06-local-allocation-v1' and ledger['review']==funding['sourceEvidence']
  and ledger['physical']==review['physical'] and ledger['source']==head and ledger['assignment']==funding['assignment']
  and type(ledger['generation']) is int and ledger['generation']==funding['generation']
  and ledger['privateBytesRecorded'] is False and ledger['nativeFundsCommitted'] is False,'distinct local allocation lineage differs')
 directory=root/'cohorts'/funding['assignment'];prep_ref=ref(directory/'review.json');prep=read(prep_ref)
 need(prep['source']==head and prep['calendar']==scope['calendar'] and prep['selection']==selected
  and prep['funding']==funding_ref and len(prep['reviews'])==4,'original owner preparation source differs')
 need(len(funding['seats'])==len(selected['seats'])==len(review['quotes'])==4
  and all(type(row['seat']) is int and row['seat']==i for rows in (funding['seats'],selected['seats'],review['quotes']) for i,row in enumerate(rows))
  and {row['holderNode'] for row in funding['seats']}==set(range(1,5)),'four exact ordered distinct holder seats required')
 commands_ref=pending['commands'];receipts,results=replay_commands(cfg,config_ref,root,commands_ref,read(commands_ref),head,selected,funding,prep)
 need(len(pending['transactions'])==4,'pending authority must retain all four original packets')
 parsed=[];ids=set();points=set()
 for seat,item in enumerate(funding['seats']):
  g=item['funding'];coin=g['coin'];w.point(coin['outpoint']);w.utxo(coin['utxoEntry']);integer(g['feeCap'])
  need(g['feeCap']==CAP and coin['utxoEntry']['isCoinbase'] is False,'original separate KEY06 fee cap/coin differs')
  need(same(coin,physical['unassignedPoolChanges']['holder'+str(item['holderNode'])]) and token(coin['outpoint']) not in leaves
   and g['sourceEvidence'] in physical['acceptedRounds'],'KEY06 must retain its exact unassigned tail apart from protected61 leaves')
  quote_row=review['quotes'][seat];answers=quote_row['fourPeers']
  need(len(answers)==4 and all(same(v,answers[0]) for v in answers),'original four native unsigned quotes differ')
  terms=answers[0];quote=terms['bindingFunding'];prepared=prep['reviews'][seat]
  need('successorProposal' in terms and 'successorProposal' in prepared and terms['successorProposal'] is None
   and prepared['successorProposal'] in (None,str(directory/f'native-proposal-{seat}.borsh')),
   'native proposal output metadata must name only its exact retained per-seat file')
  original_terms={k:v for k,v in terms.items() if k!='successorProposal'}
  prepared_terms={k:v for k,v in prepared.items() if k!='successorProposal'}
  need(terms['pinnedBlock']==head['block'] and terms['assignment']==funding['assignment'] and terms['defaultSchedule'] is True
   and terms['terms']['binding']=='TB1KEY06' and terms['terms']['enrolled'] is True
   and terms['terms']['assignment']==funding['assignment'] and type(terms['terms']['generation']) is int
   and terms['terms']['generation']==funding['generation'] and same(original_terms,prepared_terms),'native reviewed owner terms/proposal changed')
  for key in ('feeSompi','feeCapSompi','changeSompi','signatures'):integer(quote[key])
  need(quote['fundingOutpoint']==coin['outpoint'] and quote['signatures']==0 and quote['fundsCommitted'] is False
   and quote['feeCapSompi']==CAP and 0<quote['feeSompi']<=CAP and quote['changeSompi']==coin['utxoEntry']['amount']-quote['feeSompi']>0,
   'native original quote exceeds its precise fee allocation')
  need(read(quote_row['grant'])==grant(coin,g),'original unsigned quote used another grant')
  checked(g['sourceEvidence']);tail=read(g['sourceEvidence'])
  need(any(any(same(out,coin) for out in v['outputs'][1:]) for v in tail['transactions']),'fee coin lacks retained accepted-tail output')
  proof,binding,submission=results[2*seat],results[2*seat+1],results[8+seat]
  need(proof['pinnedBlock']==head['block'] and proof['assignment']==funding['assignment'] and type(proof['seat']) is int and proof['seat']==seat,
   'native possession proof has another source/seat')
  need(binding['assignment']==funding['assignment'] and type(binding['seat']) is int and binding['seat']==seat
   and binding['point']==head['parent'] and binding['fundingOutpoint']==coin['outpoint']
   and type(binding['feeSompi']) is int and binding['feeSompi']==quote['feeSompi'],'owner binding source/fee differs')
  packet_ref=ref(directory/f'seat-{seat}-key06-paid.json');packet=read(packet_ref)
  need(set(packet)<={'genesis','pinned_block','source_parent','transactions','common_panel_close','g14_approval','public_final'}
   and packet['genesis']==head['genesis'] and packet['pinned_block']==head['block'] and packet['source_parent']==head['parent']
   and all(packet.get(k) is None for k in ('common_panel_close','g14_approval','public_final'))
   and len(packet['transactions'])==len(binding['transactions'])==1,'one original native KEY06 SignedStage per seat required')
  txid=binding['transactionId'];tx=w.core(dict(packet['transactions'][0],id=txid));w.encode(tx)
  need(same(w.core(dict(binding['transactions'][0],id=txid)),tx) and submission=={'transactionIds':[txid]},'submission changes exact owner-signed bytes/ID')
  payload=w.hexbytes(tx['payload']);elected=selected['seats'][seat]
  need(len(payload)==PAYLOAD and payload[:8]==b'TB1KEY06' and payload[8:72].hex()==head['genesis']
   and payload[72:136].hex()==funding['assignment'] and payload[136:200].hex()==elected['operator']
   and payload[200:264].hex()==elected['bond']['transactionId'] and int.from_bytes(payload[264:268],'little')==elected['bond']['index']
   and payload[268]==seat and payload[8+BODY:8+BODY+PROPOSAL].hex()==prepared['proposalHex'],
   'KEY06 full payload changes native genesis/assignment/operator/Bond/seat/proposal')
  payer=w.canonical_payer(tx)
  need(tx['version']==0 and tx['lockTime']==tx['gas']==0 and tx['subnetworkId']==w.LIFECYCLE
   and len(tx['inputs'])==len(tx['outputs'])==1 and tx['inputs'][0]['sequence']==2**64-1 and tx['inputs'][0]['sigOpCount']==1
   and tx['inputs'][0]['previousOutpoint']==coin['outpoint']
   and tx['outputs'][0]=={'value':quote['changeSompi'],'scriptPublicKey':coin['utxoEntry']['scriptPublicKey']}
   and payer['scriptPublicKey']==coin['utxoEntry']['scriptPublicKey'],'signed KEY06 ordinary payer/input/change differs')
  need(txid not in ids and token(coin['outpoint']) not in points,'duplicate KEY06 carrier/fee point')
  ids.add(txid);points.add(token(coin['outpoint']))
  row={'seat':seat,'txid':txid,'feeSompi':quote['feeSompi'],'signedPacket':packet_ref,'coin':coin,
   'commandResults':[receipts[2*seat],receipts[2*seat+1],receipts[8+seat]],'transaction':tx}
  need(same(pending['transactions'][seat],row),'pending row differs from independently replayed native records');parsed.append(row)
 need(set(ledger['outpoints'])==points and len(ledger['outpoints'])==4,'four original local allocations differ')
 need(all(v['proposalHex']==prep['reviews'][0]['proposalHex'] and same(v['terms'],prep['reviews'][0]['terms']) for v in prep['reviews']),
  'original four seats do not share one native proposal')
 matches=[v for v in parsed if v['txid']==intent['txid']];need(len(matches)==1,'primary is not one of the retained four KEY06 packets')
 row=matches[0]
 need(intent['feeSompi']==row['feeSompi'] and evidence==[row['signedPacket'],evidence[1],funding_ref,funding['sourceEvidence'],prep_ref,*row['commandResults']],
  'primary intent changes exact evidence order/fee/packet')
 return {'pending':evidence[1],'source':head,'assignment':funding['assignment'],'generation':funding['generation'],
  'row':row,'allTransactionIds':[v['txid'] for v in parsed],'proposalHex':prep['reviews'][row['seat']]['proposalHex'],
  'cohortConfig':config_ref,'commands':commands_ref,'funding':funding_ref,'ownerPreparation':prep_ref}

def verify(c,observed,tx,intent,wire,callbacks):
 """Revalidate retained authority and actual current native preview before an edge."""
 w=wire;tx=w.core(tx);w.encode(tx);need(tx['id']==intent['txid'],'KEY06 intent transaction ID differs')
 need(type(c.get('actualIncluded')) is dict and tx['id'] not in c['actualIncluded'],'already accepted KEY06 cannot authorize another edge')
 authority=retained(c,intent,w);row=authority['row'];need(same(tx,row['transaction']),'current KEY06 differs from original signed packet')
 head=checkpoint(observed['checkpoint'],w);clocks=observed['templateClocks']
 need(type(clocks) is list and len(clocks)==4 and all(type(v) is dict and set(v)=={'blue','daa'} for v in clocks),'four actual candidate clocks required')
 for v in clocks:integer(v['blue']);integer(v['daa'])
 need(all(same(v,clocks[0]) for v in clocks) and clocks[0]['blue']==head['blue']+1 and clocks[0]['daa']>=head['daa'],
  'actual four candidate clocks differ from parent')
 need(head['genesis']==authority['source']['genesis'] and head['blue']>=authority['source']['blue']
  and head['daa']>=authority['source']['daa'],'current KEY06 source predates its retained preparation')
 need(len(observed['nodes'])==4 and all(tx['id'] in n['pool'] and same(w.core(dict(n['pool'][tx['id']],id=tx['id'])),tx) for n in observed['nodes'])
  and type(observed['poolFees'][tx['id']]) is int and observed['poolFees'][tx['id']]==row['feeSompi'],
  'all four current pending KEY06 bodies/fees must equal original bytes')
 roots=[]
 for node in observed['nodes']:
  t=node['template'];h=t['block']['header'];w.hexbytes(h['palwStateRoot'],64)
  need(t['isSynced'] is True and h['parentsByLevel'][0]==[head['block']] and type(h['blueScore']) is int
   and h['blueScore']==clocks[0]['blue'] and type(h['daaScore']) is int and h['daaScore']==clocks[0]['daa'],
   'actual native template parent/clock differs')
  roots.append(h['palwStateRoot'])
 need(len(set(roots))==1,'four current native template roots differ')
 source=callbacks['public_rows'](c,head);need(source['checkpoint']==head,'current authenticated source checkpoint differs')
 ident=w.hexbytes(authority['assignment'],64)+bytes([row['seat']]);rows=source['rows']
 need(b'TB1/common-role/keys/v1/'+ident not in rows and b'TB1SCN01'+ident not in rows,
  'KEY06 seat is already selected/consented; only actual acceptance history may continue')
 p=row['coin']['outpoint']
 need(b'G14SOWN2'+w.hexbytes(p['transactionId'],64)+integer(p['index'],32).to_bytes(4,'big') not in rows,'KEY06 fee input became supplier-reserved')
 key=f"{head['block']}/{clocks[0]['daa']}/{tx['payload']}"
 raw=callbacks['native_four'](c,head,'getPalwFenceSchedule',{'view':'tb1-key-binding-preview','key':key})
 need(type(raw) is list and len(raw)==4 and all(same(v,raw[0]) for v in raw),'four exact current native preview replies required')
 values=[]
 for response in raw:
  need(set(response)=={'available','found','nowDaa','viewJson'} and response['available'] is True and response['found'] is True
   and type(response['nowDaa']) is int and response['nowDaa']==head['daa'] and type(response['viewJson']) is str,
   'current native signed KEY06 preview rejected exact full payload')
  value=decode(response['viewJson'])
  need(set(value)=={'point','candidateDaa','committedRoot'} and value['point']==head['block']
   and type(value['candidateDaa']) is int and value['candidateDaa']==clocks[0]['daa']
   and value['committedRoot']==roots[0],'native KEY06 preview parent/candidate/root differs')
  values.append(value)
 return {'schema':'same-claim-native-key06-primary-authority-v1','verifier':ref(Path(__file__).resolve()),
  'kind':'successor-key06','transactionId':tx['id'],'seat':row['seat'],'assignment':authority['assignment'],
  'origin':authority,'currentSource':copy.deepcopy(head),'candidateClock':copy.deepcopy(clocks[0]),
  'nativeCommittedRoot':roots[0],'nativeQuery':{'view':'tb1-key-binding-preview','key':key},'fourNativePreviews':raw,
  'authenticatedParentState':source['proofReference'],'localSignatureVerification':False,
  'selectedAcceptanceVerified':False,'signaturesCreated':0,'transactionsSubmitted':0,'clockWrites':0}
