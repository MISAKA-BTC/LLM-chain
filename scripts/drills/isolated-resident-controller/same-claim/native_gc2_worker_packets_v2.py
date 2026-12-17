#!/opt/homebrew/bin/python3
"""Read-only existing-P2 PLAN6/DEAL2 worker framing, journal and native evidence.
No signing, submission, key loading, mining or independent consensus admission.
Every potentially selected carrier requires a real same-parent Node1 native
proposal witness and its later native paid-event receipt. C1 is a separate ordinary service, outside this module.
"""
from __future__ import annotations
import copy,hashlib,importlib.util,json,re,struct
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
WIRE=EV/'native_worker_wire.py';WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
PINS=EV/'native-gc2-worker-source-pins-v2.json';PINS_SHA='f649bf5a1b240e0578271cf0bc27efa94c23e56c02d144d022e89d10fb31f398'
SIG=4627;KEY=2592;GRANT_BYTES=21288;POLICY_BYTES=784;PENDING_FIXED=22148
PLAN_AUTH=b'gc2/dealer-plan-authorization/v2/'
FUNDING_AUTH=b'gc2/dealer-freeze-authorization/v1/'
PENDING=b'gc2/native-pending-funding/v1/'
BOOKING=b'gc2/dealer-conditional-capacity/v3/'
ACTIVE=b'gc2/active-dealer-slot/v1/'
PAID=b'gc2/dealer-stage-payment/v3/'
EVENT=b'gc2/dealer-publication-event/v1/'
MILESTONE=b'gc2/dealer-publication-milestone/v1/'
FEE_LOCK=b'gc2/native-service-fee-lock/v1/'
CHANGE=b'gc2/dealer-stage-change/v3/'
PRODUCER=EV/'native_worker_producer_policy_v1.py';PRODUCER_SHA='ebcd7e15b920c361afc734504b436a9d79a8d98bb9e92a251c85dfe6c25472bc'
KINDS={'preparation':4,'close':5,'consent':6,'batch':7,'certificate':8}
REFERENCES={b'GC2PREP1':('preparation',1,4),b'GC2CLS01':('close',3,4),b'GC2CRT01':('certificate',4,6)}
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(raw):return hashlib.sha256(raw).hexdigest()
def h(domain,raw):return hashlib.sha3_512(domain+raw).digest()
def producer_policy():
 raw=PRODUCER.read_bytes();need(hashlib.sha256(raw).hexdigest()==PRODUCER_SHA,'native producer policy source changed')
 need(PRODUCER.is_absolute() and PRODUCER.is_file() and not PRODUCER.is_symlink()
      and PRODUCER.resolve(strict=True)==PRODUCER,'noncanonical native producer policy')
 spec=importlib.util.spec_from_file_location('native_worker_producer_admission_policy',PRODUCER)
 value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value);return value

def hx(v,n=64):
 need(isinstance(v,str) and re.fullmatch('[0-9a-f]{'+str(2*n)+'}',v) is not None,'noncanonical fixed GC2 hex')
 return bytes.fromhex(v)
def nonzero(raw):
 need(len(raw)==64 and any(raw),'zero or short native GC2 identity');return raw.hex()
def refrow(key,raw):return {'keyHex':key.hex(),'sha256':sha(raw),'bytes':len(raw)}
def point_token(v):return v['transactionId']+':'+str(v['index'])
def required(rows,key,n=None,limit=1<<20):
 raw=rows.get(key);need(isinstance(raw,bytes) and len(raw)<=limit and (n is None or len(raw)==n),
                      'missing or malformed authenticated GC2 row: '+key[:48].hex())
 return raw
class Reader:
 def __init__(self,raw):
  need(isinstance(raw,bytes) and len(raw)<=1<<20,'bounded public GC2 row required');self.raw=raw;self.pos=0
 def take(self,n):
  need(0<=n<=len(self.raw)-self.pos,'truncated GC2 field');v=self.raw[self.pos:self.pos+n];self.pos+=n;return v
 def u(self,n):return int.from_bytes(self.take(n),'little')
 def hash(self):return nonzero(self.take(64))
 def point(self):return {'transactionId':self.hash(),'index':self.u(4)}
 def context(self):return {'block':self.hash(),'daa':self.u(8),'blue':self.u(8),'subsidy':self.u(8)}
 def finish(self):need(self.pos==len(self.raw),'trailing GC2 bytes')
def envelope(r):
 v=dict(zip(('maxPayloadBytes','maxInputs','maxOutputs','maxSignatureScriptBytes','maxOutputScriptBytes','maxSigOps','maxStorageMass'),
            (r.u(8),r.u(4),r.u(4),r.u(8),r.u(8),r.u(8),r.u(8))))
 need(0<v['maxInputs']<=64 and 0<v['maxOutputs']<=64 and all(v[k]>0 for k in v),'invalid GC2 native envelope')
 return v
def authorization(raw,version):
 r=Reader(raw);v={'version':r.u(2)}
 for key in ('protocolProfile','reservation','grant','transaction','acceptedBlock'):v[key]=r.hash()
 v['acceptedDaa']=r.u(8);v['packetCommitment']=r.hash();r.finish()
 need(v['version']==version,'GC2 authorization version differs');return v
def source_contract(rows,reservation):
 """Decode immutable source rows only after four native preimage/aux-root proofs.
 The header proves its parent state. This result does not claim current tip state.
 """
 rid=hx(reservation);key=PENDING+rid;raw=required(rows,key,limit=PENDING_FIXED+64*68)
 r=Reader(raw);round_={}
 for name in ('network','genesis','dealerProfile','authorization','slot','rosterRoot'):round_[name]=r.hash()
 for name in ('closeBlue','releaseFromDaa','deadlineExclusiveDaa'):round_[name]=r.u(8)
 round_raw=raw[:408];round_ref=h(b'MISAKA/PALW/GC2/TB1/gate-c-round/v1',round_raw).hex()
 anchor=r.hash();reserved=r.hash();exchange_from=r.u(8);exchange_until=r.u(8)
 holders=[r.take(KEY) for _ in range(4)];channels=[r.take(KEY) for _ in range(4)]
 need(r.pos==GRANT_BYTES and reserved==reservation and exchange_from<exchange_until<round_['closeBlue']
      and 0<round_['releaseFromDaa']<round_['deadlineExclusiveDaa']<(1<<64)-1
      and all(any(v) for v in holders+channels) and len(set(holders))==len(set(channels))==4,'GC2 grant bounds/roster differ')
 auth_raw=raw[:192]+bytes(64)+raw[256:GRANT_BYTES]
 need(h(b'MISAKA/PALW/GC2/TB1/dealer-authorization/v1',auth_raw).hex()==round_['authorization'],
      'GC2 grant authorization preimage differs')
 start=r.pos;policy={}
 for name in ('dealerPrincipal','retentionAfterCertificateDaa','retainedExtraBytes','minimumAdmissionFee','feesPerServiceUnit'):policy[name]=r.u(8)
 policy['admission']=envelope(r);supply={'positions':r.u(2),'total':[r.u(8) for _ in range(6)],'ordinary':[r.u(8) for _ in range(6)]}
 for name in ('retainedBytes','ioAvailable','transportAvailable'):supply[name]=r.u(8)
 policy['shared']=supply;policy['stages']=[]
 for i in range(7):
  stage={'envelope':envelope(r),'units':r.u(2),'afterPreviousDaa':r.u(8),'verificationUnits':r.u(8),'ioBytes':r.u(8),'transportBytes':r.u(8)}
  need(stage['units']>0,'empty GC2 stage quota');policy['stages'].append(stage)
 need(r.pos-start==POLICY_BYTES and policy['feesPerServiceUnit']>0 and 0<sum(s['units'] for s in policy['stages'])<=16384,
      'GC2 policy extent/unit budget differs')
 policy['id']=h(b'MISAKA/PALW/GC2/TB1/dealer-capacity-policy/v1',raw[start:r.pos]).hex()
 budget=r.hash();until=r.u(8);count=r.u(4);need(0<count<=64,'GC2 original fee set exceeds bound')
 inputs=[r.point() for _ in range(count)];r.finish()
 need(len(raw)==PENDING_FIXED+68*count and len({point_token(v) for v in inputs})==count
      and until==round_['deadlineExclusiveDaa']+policy['retentionAfterCertificateDaa'],'GC2 fee inputs/retention differ')
 sources=[refrow(key,raw)]
 values=[]
 for prefix,version in ((PLAN_AUTH,6),(FUNDING_AUTH,1)):
  key=prefix+rid;raw_auth=required(rows,key,394);value=authorization(raw_auth,version)
  need(value['reservation']==reservation and value['grant']==round_['authorization'],'GC2 paid authorization changes grant')
  values.append(value);sources.append(refrow(key,raw_auth))
 plan,funded=values
 need(plan['protocolProfile']==funded['protocolProfile'] and plan['acceptedDaa']<=funded['acceptedDaa'],'GC2 PLAN/DEAL identity/order differs')
 key=BOOKING+rid;booking_raw=required(rows,key,960);b=Reader(booking_raw)
 booking={'version':b.u(2)}
 for name in ('profile','reservation','policy','source','sponsor'):booking[name]=b.hash()
 booking['retainedBytes']=b.u(8);booking['stages']=[]
 for index,stage in enumerate(policy['stages']):
  row={'stage':index,'sourceDaa':b.u(8),'deadlineDaa':b.u(8),'minimumPredecessorEdges':b.u(8),'unitQuota':b.u(2),
       'demand':[b.u(8) for _ in range(6)],'io':b.u(8),'transport':b.u(8)}
  need(row['sourceDaa']<=row['deadlineDaa'] and row['unitQuota']==stage['units']
       and row['minimumPredecessorEdges']==stage['afterPreviousDaa'] and row['demand'][0]==1
       and row['demand'][4]==stage['envelope']['maxStorageMass'] and row['demand'][5]==stage['verificationUnits']
       and row['io']==stage['ioBytes'] and row['transport']==stage['transportBytes'],'GC2 original booking changes stage policy')
  booking['stages'].append(row)
 b.finish()
 need(booking['version']==6 and booking['profile']==plan['protocolProfile'] and booking['reservation']==reservation
      and booking['policy']==policy['id'] and booking['source']==plan['packetCommitment'],'GC2 original conditional booking differs')
 sources.append(refrow(key,booking_raw))
 return {'schema':'same-claim-native-gc2-contract-v1','reservation':reservation,'slot':round_['slot'],'round':round_,
  'roundRef':round_ref,'protocolProfile':plan['protocolProfile'],'authorityAnchor':anchor,
  'exchangeFromBlue':exchange_from,'exchangeUntilBlue':exchange_until,'holderKeyHashes':[
   hashlib.blake2b(v,digest_size=64,key=b'kaspa-pq-v2/address/mldsa87').hexdigest() for v in holders],
  'grantSha256':sha(raw[:GRANT_BYTES]),'policy':policy,'paymentBudget':budget,'untilDaa':until,'originalFeeInputs':inputs,
  'plan':plan,'funding':funded,'booking':booking,'sourceRows':sources}
def packet_names():
 names=['gc2-preparation.packet','gc2-close.packet','gc2-consent.packet','gc2-batch.packet','gc2-certificate.packet']
 names += [f'gc2-ready-{d}-{s}.packet' for d in range(4) for s in range(4)]
 names += [f'gc2-vss-{d}-{s}-{p}-{t}.packet' for d in range(4) for s in range(4) for p in range(3) for t in (range(4) if p<2 else range(1))]
 need(len(names)==len(set(names))==165,'GC2 routing population differs');return names
def field(raw):
 need(len(raw)==66 and raw[0]<=1 and not(raw[0]==1 and all(v==255 for v in raw[1:])),'noncanonical native TB1 field')
def release_rows(payload,round_ref):
 need(payload[:8]==b'TB1REL01' and len(payload)<=65536,'GC2 release tag/extent differs')
 pos=8
 def take(n):
  nonlocal pos
  need(0<=n<=len(payload)-pos,'truncated GC2 release');v=payload[pos:pos+n];pos+=n;return v
 def be():return int.from_bytes(take(4),'big')
 count=be();need(3<=count<=4,'GC2 release requires bounded native quorum');out=[]
 for _ in range(count):
  size=be();need(204+3*70<=size<=204+4*70,'GC2 native release message length differs')
  message=take(size);signature=take(SIG)
  need(message[:4]==(64).to_bytes(4,'big') and message[4:68].hex()==round_ref,'GC2 release round differs')
  holder=int.from_bytes(message[196:200],'big');n=int.from_bytes(message[200:204],'big')
  need(0<=holder<4 and 3<=n<=4 and size==204+70*n and (not out or out[-1]['holder']<holder),'GC2 release holder/order differs')
  dealers=[]
  for i in range(n):
   raw=message[204+70*i:274+70*i];dealer=int.from_bytes(raw[:4],'big');field(raw[4:])
   need(dealer<4 and (not dealers or dealers[-1]<dealer),'GC2 release dealer order differs');dealers.append(dealer)
  row={'holder':holder,'qualification':nonzero(message[68:132]),'freeze':nonzero(message[132:196]),'dealers':dealers,
       'signedPacketHex':(message+signature).hex()}
  if out:need(all(row[k]==out[0][k] for k in ('qualification','freeze','dealers')),'GC2 release rows disagree')
  out.append(row)
 need(pos==len(payload),'trailing GC2 release bytes');return out
def inspect(tx,entry,scope,candidateClock):
 """Framing only; known deferred packets do not need the current phase yet."""
 slot=entry['assignment'];hx(slot);need(entry['packet'] in packet_names(),'unknown GC2 fee packet name')
 contracts=scope['gc2Contracts'];need(isinstance(contracts,dict) and slot in contracts,'GC2 slot is outside explicit scope')
 contract=contracts[slot];need(contract['slot']==slot,'GC2 contract map changed slot')
 encoded=tx['payload'];need(isinstance(encoded,str) and len(encoded)%2==0 and len(encoded)<=131072 and re.fullmatch('[0-9a-f]*',encoded) is not None,'noncanonical GC2 payload hex')
 raw=bytes.fromhex(encoded);need(tx['subnetworkId']=='4b'+'00'*19,'invalid GC2 lifecycle body')
 round_=contract['round'];round_ref=contract['roundRef'];name=entry['packet'];tag=raw[:8]
 result={'family':'existing-p2-gc2','purpose':'GC2','slot':slot,'reservation':contract['reservation'],'round':round_ref,
         'packet':name,'payloadSha256':sha(raw),'payloadBytes':len(raw)}
 if tag in REFERENCES:
  kind,count,stage=REFERENCES[tag];need(len(raw)==8+64*count and name=='gc2-'+kind+'.packet','GC2 fixed reference differs')
  words=[nonzero(raw[8+64*i:72+64*i]) for i in range(count)];need(words[0]==slot,'GC2 reference changes slot')
  if kind=='close':result.update(claim=words[1],preparation=words[2])
  if kind=='certificate':result.update(close=words[1],batch=words[2],consent=words[3])
 elif tag==b'TB1VSP01':
  need(len(raw)>=145+SIG and raw[8:72].hex()==round_ref,'GC2 VSS round/extent differs')
  dealer=int.from_bytes(raw[136:140],'big');sender=int.from_bytes(raw[140:144],'big');stage=raw[144]
  need(dealer<4 and sender<4 and stage<3,'GC2 VSS seat/phase differs')
  body=raw[145:-SIG];dst=0
  if stage<2:
   need(len(body)==4+(2 if stage==0 else 4)*66,'GC2 VSS field extent differs')
   dst=int.from_bytes(body[:4],'big');need(dst<4 and (sender!=dst if stage==0 else sender==dealer),'GC2 VSS sender/destination invalid')
   for i in range(4,len(body),66):field(body[i:i+66])
  else:need(not body,'GC2 Consistent body must be empty')
  need(name==f'gc2-vss-{dealer}-{sender}-{stage}-{dst}.packet','GC2 VSS packet name differs')
  kind=('complaint','reveal','consistent')[stage]
  result.update(dealer=dealer,sender=sender,destination=dst,precedingCut=nonzero(raw[72:136]))
 elif tag==b'TB1RDY01':
  need(len(raw)==4839 and raw[8:12]==(64).to_bytes(4,'big') and raw[12:76].hex()==round_ref,'GC2 Ready framing/round differs')
  dealer=int.from_bytes(raw[76:80],'big');sender=int.from_bytes(raw[80:84],'big')
  need(dealer<4 and sender<4 and name==f'gc2-ready-{dealer}-{sender}.packet','GC2 Ready route differs')
  kind='ready';stage=3;result.update(dealer=dealer,sender=sender,destination=0,
   transcriptRoot=nonzero(raw[84:148]),endAnchor=nonzero(raw[148:212]))
 elif tag==b'GC2FRZ01':
  need(name=='gc2-consent.packet' and len(raw)==14742,'GC2 consent framing differs')
  r=Reader(raw[8:858]);statement={'version':r.u(2)}
  for n in ('protocolProfile','dealerProfile','round','authorization','preparation','qualification','original','g14',
            'frozenSelection','selectionPolicy','close','securityParent','freeze'):statement[n]=r.hash()
  statement['releaseFromDaa']=r.u(8);statement['deadlineExclusiveDaa']=r.u(8);r.finish()
  need(statement['version']==1 and statement['protocolProfile']==contract['protocolProfile']
       and statement['dealerProfile']==round_['dealerProfile'] and statement['round']==round_ref
       and statement['authorization']==round_['authorization']
       and all(statement[n]==round_[n] for n in ('releaseFromDaa','deadlineExclusiveDaa'))
       and statement['close'] not in (statement['securityParent'],statement['original'],statement['g14']),
       'GC2 consent changes native protocol/round/authority/window')
  seats=[raw[858+i*4628] for i in range(3)];need(seats==sorted(set(seats)) and seats[-1]<4,'GC2 consent quorum seats differ')
  kind='consent';stage=4;result.update(statement=statement,signers=seats,
   statementMessage=h(b'MISAKA/PALW/GC2/TB1/freeze-consent/v1',raw[8:858]).hex())
 elif tag==b'TB1REL01':
  need(name=='gc2-batch.packet','GC2 release packet name differs');kind='batch';stage=5;result['rows']=release_rows(raw,round_ref)
 else:raise RuntimeError('unknown existing-P2 GC2 worker payload')
 need(type(candidateClock['blue']) is int and type(candidateClock['daa']) is int and 0<=candidateClock['daa']<round_['deadlineExclusiveDaa'],
      'GC2 prospective source is beyond original signed lifetime')
 need(len(raw)<=contract['policy']['stages'][stage]['envelope']['maxPayloadBytes'],'GC2 payload exceeds original stage envelope')
 result.update(kind=kind,stage=stage,publicationKind=stage if stage<4 else KINDS[kind]);return result
def exact_public(observed,group,relative,expected,w):
 path=Path(group['journal'])/relative;raw,reference=w.public_file(path,max(1,len(expected)))
 need(raw==expected,'native GC2 retained bytes differ: '+relative)
 need(observed['protected'].get(group['journal'],{}).get(relative)=={'bytes':len(raw),'sha256':reference['sha256']},
      'native GC2 record absent from exact current protected inventory: '+relative)
 return reference
def authority_binding(tx,head,entry,coins,cap,w):
 unsigned=copy.deepcopy(w.core(tx))
 for i in unsigned['inputs']:i['signatureScript']=''
 unsigned['id']=w.transaction_id(unsigned)
 prefix=hx(head['genesis'])+hx(head['params'],32)+hx(head['schedule'],32)+hx(entry['assignment'])+w.text(entry['packet'])+w.u64(cap)
 if entry['outpoint']=='gc2-reservation':
  funded=w.u32(len(coins))+b''.join(w.point(v['outpoint'])+w.utxo(v['utxoEntry']) for v in coins)
 else:
  need(len(coins)==1 and entry['outpoint']==point_token(coins[0]['outpoint']),'GC2 explicit fee point differs')
  funded=w.point(coins[0]['outpoint'])+w.utxo(coins[0]['utxoEntry'])
 return prefix+funded+w.encode(unsigned)
def verify_journal(tx,head,entry,group,contract,coins,observed,w):
 """Public inputs in transaction order; caller authenticates fresh four-peer UTXOs."""
 t=w.core(tx);inputs=t['inputs'];out=t['outputs'];payer=group['payerScriptPublicKey']
 need(t['version']==0 and t['subnetworkId']==w.LIFECYCLE and t['gas']==t['lockTime']==0
      and 1<=len(inputs)<=64 and len(out)==1 and len(coins)==len(inputs),'GC2 native sponsor shape differs')
 need(payer=='000076c440'+contract['booking']['sponsor']+'88a6','GC2 payer differs from original native PLAN6 sponsor')
 cap=min(entry['maximumFeeSompi'],contract['policy']['feesPerServiceUnit'])
 need(type(cap) is int and cap>0,'GC2 effective fee cap missing')
 seen=set();total=0;key_hashes=[];references=[]
 for inp,coin in zip(inputs,coins,strict=True):
  p=point_token(inp['previousOutpoint'])
  need(p not in seen and inp['previousOutpoint']==coin['outpoint'] and inp['sequence']==(1<<64)-1 and inp['sigOpCount']==1,
       'GC2 input sequence, uniqueness or original order differs')
  seen.add(p);w.utxo(coin['utxoEntry']);need(coin['utxoEntry']['scriptPublicKey']==payer,'GC2 source owner differs')
  one=copy.deepcopy(t);one['inputs']=[inp];signer=w.canonical_payer(one)
  need(signer['scriptPublicKey']==payer,'GC2 canonical signer does not own all original sources');key_hashes.append(signer['publicKeySha256'])
  total+=coin['utxoEntry']['amount'];need(total<(1<<64),'GC2 source amount overflow')
  name=f"common-fee-{inp['previousOutpoint']['transactionId']}-{inp['previousOutpoint']['index']}"
  references.append(exact_public(observed,group,name,w.digest(w.hexbytes(t['payload'])),w))
 need(len(set(key_hashes))==1 and out[0]['scriptPublicKey']==payer and 0<out[0]['value']<total,'GC2 change signer/value differs')
 fee=total-out[0]['value'];need(0<fee<=cap,'GC2 exact sponsor fee exceeds original effective cap')
 action=w.action_id(head['genesis'],entry['assignment'],entry['packet']);body=w.encode(t)
 references.append(exact_public(observed,group,'funded-action-'+action+'.signed',w.digest(body)+body,w))
 references.append(exact_public(observed,group,'funded-action-'+action+'.intent',
  w.digest(authority_binding(t,head,entry,coins,cap,w)),w))
 if entry['outpoint']=='gc2-reservation':
  root='gc2-fee-'+entry['assignment']+'-'+entry['packet']
  references.append(exact_public(observed,group,root+'.inputs',w.u32(len(coins))+b''.join(w.point(v['outpoint']) for v in coins),w))
  references.append(exact_public(observed,group,root+'.signed',body,w))
 else:
  p=inputs[0]['previousOutpoint'];references.append(exact_public(observed,group,f"common-fee-{p['transactionId']}-{p['index']}.borsh",body,w))
 return {'txid':t['id'],'nativeBorshSha256':sha(body),'action':action,'slot':entry['assignment'],'packet':entry['packet'],
         'inputs':coins,'feeSompi':fee,'maximumFeeSompi':cap,'payerScriptPublicKey':payer,'journal':references,
         'localCryptographicSignatureVerification':False,'requiresNativeProducerWitnessAndPaidAcceptance':True}
def public_source(c,head,callbacks):
 source=callbacks['public_rows'](c,head);proofs=source['fourProofs']
 need(source['checkpoint']==head and source['committedState']=={
  'point':head['parent'],'root':head['palwCommitment'],'committedBy':head['block']},'GC2 public source parent/root differs')
 need(len(proofs)==4 and all(v==proofs[0] for v in proofs),'four GC2 public proofs differ')
 for p in proofs:
  need(p['available'] and p['collection']=='kernel-aux-v32' and p['blockHash']==head['block']
       and p['header']['palwStateRoot']==head['palwCommitment'],'GC2 proof scope differs')
 rows=source['rows'];need(all(isinstance(k,bytes) and isinstance(v,bytes) for k,v in rows.items()),'GC2 native row types differ')
 return rows,{'committedState':source['committedState'],'proofReference':source.get('proofReference'),
  'fourProofSha256':[sha(json.dumps(p,sort_keys=True,separators=(',',':')).encode()) for p in proofs],
  'verification':'callback pinned native preimage and canonical aux-root decoder, all four peers',
  'doesNotClaimTipPoststate':True}
def view(c,head,method,args,callbacks):
 rows=callbacks['native_four'](c,head,method,args)
 need(len(rows)==4 and all(v==rows[0] for v in rows),'four native GC2 replies differ');return rows,rows[0]
def payer_coins(c,observed,group,tx,w,callbacks):
 head=observed['checkpoint'];proofs,value=view(c,head,'getUtxosByAddresses',{'addresses':[group['payerAddress']]},callbacks)
 inventory=value['entries'];need(len(inventory)<=4096,'bounded GC2 sponsor UTXO inventory exceeded')
 mine={}
 for coin in inventory:
  need(coin['address']==group['payerAddress'],'GC2 UTXO reply changes payer address')
  token=point_token(coin['outpoint']);need(token not in mine,'duplicate native GC2 coin');mine[token]=coin
 coins=[]
 for inp in w.core(tx)['inputs']:
  key=point_token(inp['previousOutpoint']);need(key in mine,'current original GC2 input is unavailable');coins.append(mine[key])
 return coins,proofs
def canonical_tx(value,w):
 v=copy.deepcopy(value);reported=v.get('id') or (v.get('verboseData') or {}).get('transactionId')
 v['id']=reported or '00'*64;computed=w.transaction_id(v)
 need(reported is None or reported==computed,'GC2 RPC cached/verbose transaction ID differs')
 v['id']=computed;return w.core(v)
def template_evidence(observed,tx,w):
 policy=producer_policy();witness=policy.evidence(observed,tx,w)
 return policy.actual_clock(observed),witness
def verify_source(c,observed,tx,entry,group,packet,wire,callbacks):
 """Current source, stage and journal checks; no producer witness or payload admission."""
 w=wire;head=observed['checkpoint'];clock=producer_policy().actual_clock(observed)
 need(packet==inspect(tx,entry,c['workerScope'],clock),'GC2 parsed packet changed')
 rows,source=public_source(c,head,callbacks);contract=source_contract(rows,packet['reservation'])
 need(contract==c['workerScope']['gc2Contracts'][packet['slot']] and contract['round']['genesis']==head['genesis'],
      'GC2 immutable funded contract changed')
 loaded_profile=producer_policy().current_gc2_profile(observed,contract)
 slot=hx(packet['slot']);active=required(rows,ACTIVE+slot,GRANT_BYTES)
 need(sha(active)==contract['grantSha256'],'GC2 active original grant differs')
 replies,v=view(c,head,'getPalwFenceSchedule',{'view':'gc2-conditional-status-v6',
   'key':'/'.join((head['block'],packet['reservation'],str(clock['blue']),str(clock['daa'])))},callbacks)
 need(v['available'] and v['found'] and v['nowDaa']==head['daa'],'GC2 actual native status unavailable')
 status=json.loads(v['viewJson']);stage=packet['stage'];policy=contract['policy']['stages'][stage]
 need(status['statusViewVersion']==status['version']==6 and status['point']==head['block']
      and status['stateDaa']==head['daa'] and status['stateBlue']==head['blue']
      and status['candidateBlue']==clock['blue'] and status['candidateDaa']==clock['daa']
      and status['reservation']==contract['reservation'] and status['slot']==contract['slot']
      and status['profile']==contract['protocolProfile'] and status['acceptedPlan']==contract['plan']['transaction']
      and status['planAcceptedAt']==contract['plan']['acceptedBlock'] and status['authorityAnchor']==contract['authorityAnchor']
      and status['holderKeyHashes']==contract['holderKeyHashes'] and status['funded'] is True and status['activated'] is True
      and status['nextEligibleStage']==stage and status['sharedCapacityAtCandidate'] is True
      and status['status']=='candidateEligibleSubjectToCarrierChecks','GC2 native actual stage or authority differs')
 window=contract['booking']['stages'][stage]
 need(window['sourceDaa']<=clock['daa']<=window['deadlineDaa'] and len(status['stages'])==7,'GC2 actual source leaves signed stage window')
 for original,actual in zip(contract['booking']['stages'],status['stages'],strict=True):
  need(all(actual[k]==original[k] for k in ('stage','unitQuota','sourceDaa','deadlineDaa','minimumPredecessorEdges')),'GC2 native status changes original window')
 if stage<4:need(clock['blue']>=contract['exchangeUntilBlue'] and clock['daa']<contract['round']['releaseFromDaa'],'GC2 VSS outside original lifetime')
 if packet['kind']=='preparation':need(clock['blue']<contract['round']['closeBlue'],'GC2 preparation leaves no close position')
 if packet['kind']=='close':
  need(clock['blue']<=contract['round']['closeBlue'] and status['claimUse']['claim']==packet['claim'],'GC2 close changes actual reserved Claim')
 if packet['kind'] in ('preparation','close','consent'):need(clock['daa']<contract['round']['releaseFromDaa'],'GC2 freeze signing window closed')
 coins,utxos=payer_coins(c,observed,group,tx,w,callbacks)
 journal=verify_journal(tx,head,entry,group,contract,coins,observed,w)
 need(journal['feeSompi']==observed['poolFees'][tx['id']],'GC2 native mempool fee differs')
 envelope_=policy['envelope'];need(len(coins)<=envelope_['maxInputs'] and len(tx['outputs'])<=envelope_['maxOutputs']
    and sum(i['sigOpCount'] for i in tx['inputs'])<=envelope_['maxSigOps'],'GC2 input/output/sigop envelope exceeded')
 source_records=[]
 if packet['kind'] not in ('preparation','close','certificate'):
  source_records.append(exact_public(observed,group,'gc2-'+packet['slot']+'-'+entry['packet'],w.hexbytes(tx['payload']),w))
 if packet['kind']=='consent':
  raw=w.hexbytes(tx['payload'])
  for i,seat in enumerate(packet['signers']):
   token='freeze-'+packet['statementMessage']+'-'+str(seat)+'.packet';direct='gc2-'+packet['slot']+'-'+token
   if len(direct)>255:direct='gc2-signed-'+hashlib.blake2b(b'MISAKA/PALW/local/gc2-dealer-file/v1'+slot+token.encode(),digest_size=32).hexdigest()+'.packet'
   source_records.append(exact_public(observed,group,direct,raw[858+i*4628:858+(i+1)*4628],w))
 return {'kind':'native-gc2-worker-current-source-evidence-v2','point':head['block'],'candidateClock':clock,'packet':packet,
  'journal':journal,'publicParentState':source,'nativeConditionalStatus':replies,'nativeSponsorUtxos':utxos,
  'sourceRecords':source_records,'nativeLoadedProfile':loaded_profile,
  'nativePayloadAdmission':False,'conditionalServiceRecognizedAtCandidate':True,
  'independentPayloadPreviewAvailable':False,'conditionalStatusAloneIsAdmission':False,
  'requiresLaterPaidEventReceipt':True,'localCryptographicSignatureVerification':False,
  'signatures':0,'submissions':0,'privateKeyReads':0}
def verify(c,observed,tx,entry,group,packet,wire,callbacks):
 source=verify_source(c,observed,tx,entry,group,packet,wire,callbacks)
 clock,witness=template_evidence(observed,tx,wire)
 need(clock==source['candidateClock'],'GC2 witness/source candidate differs')
 return dict(source,kind='native-gc2-worker-producer-admission-evidence-v2',
  nativeProducerAdmission=witness,nativeTemplateMembership=witness['memberships'],
  nativePayloadAdmission='actual same-parent Node1 prepare_candidate_gc2_stage and relay_funded_stage witness')

def signed_transaction_hash(tx,w):
 t=w.core(tx);raw=w.u16(t['version'])+w.u64(len(t['inputs']))
 for i in t['inputs']:
  script=w.hexbytes(i['signatureScript']);raw+=w.point(i['previousOutpoint'])+w.u64(len(script))+script+w.u8(i['sigOpCount'])+w.u64(i['sequence'])
 raw+=w.u64(len(t['outputs']))
 for o in t['outputs']:
  version,script=w.spk(o['scriptPublicKey']);raw+=w.u64(o['value'])+w.u16(version)+w.u64(len(script))+script
 payload=w.hexbytes(t['payload']);raw+=w.u64(t['lockTime'])+w.hexbytes(t['subnetworkId'],20)+w.u64(t['gas'])+w.u64(len(payload))+payload
 if t['mass']>0:raw+=w.u64(t['mass'])
 return hashlib.blake2b(raw,digest_size=64,key=b'TransactionHash64').hexdigest()
def accepted_payment(rows,tx,packet,contract,sourceBlock,w):
 """Decode only authenticated committed parent-state rows, not a body-only success."""
 txid=w.transaction_id(tx);key=PAID+hx(txid);raw=required(rows,key,limit=710);r=Reader(raw);row={'version':r.u(2)}
 for n in ('profile','event','slot','reservation','budget','txid','signedTransactionHash'):row[n]=r.hash()
 row['source']=r.context();row['accepted']=r.context();row['stage']=r.u(1);row['unit']=r.u(2);row['feeSompi']=r.u(8)
 option=r.u(1);need(option in (0,1),'GC2 previous-payment option differs');row['previous']=r.hash() if option else None;r.finish()
 need(row['version']==3 and row['profile']==contract['protocolProfile'] and row['slot']==packet['slot']
      and row['reservation']==contract['reservation'] and row['budget']==contract['paymentBudget'] and row['txid']==txid
      and row['signedTransactionHash']==signed_transaction_hash(tx,w) and row['source']['block']==sourceBlock
      and row['stage']==packet['stage'] and row['unit']<contract['policy']['stages'][row['stage']]['units']
      and row['source']['blue']<row['accepted']['blue']
      and row['source']['daa']<=row['accepted']['daa'] and row['accepted']['block']!=sourceBlock
      and 0<row['feeSompi']<=contract['policy']['feesPerServiceUnit']
      and row['accepted']['daa']<=contract['booking']['stages'][row['stage']]['deadlineDaa'],'GC2 actual paid source/acceptance differs')
 event_key=EVENT+hx(row['event']);event=required(rows,event_key,1092);e=Reader(event);version=e.u(2)
 ids={n:e.hash() for n in ('profile','slot','reservation','event')};point=e.context()
 parent=e.hash();event_tx=e.hash();marker=e.hash();stage=e.u(1);kind=e.u(1)
 terms={n:e.take(64).hex() for n in ('preparation','claim','close','consent','batch','selection','round','qualification')}
 first_share=e.u(8);e.take(32);e.finish()
 need(version==1 and all(ids[n]==row[n] for n in ('profile','slot','reservation','event')) and point==row['source']
      and event_tx==txid and stage==row['stage'] and kind==packet['publicationKind'] and terms['round']==packet['round']
      and parent!=sourceBlock and row['previous']!=txid,'GC2 paid event differs from original source')
 identity=b''
 if packet['stage']<4:
  identity=h(b'MISAKA/PALW/GC2/TB1/public-action/v1',hx(packet['round'])+bytes((packet['stage'],packet['dealer'],packet['sender']))+struct.pack('<I',packet['destination']))
 expected=h(b'MISAKA/PALW/GC2/TB1/publication-event/v1',hx(contract['protocolProfile'])+hx(packet['round'])+bytes((kind,))+struct.pack('<Q',len(identity))+identity).hex()
 need(row['event']==expected,'GC2 event does not identify the exact original public action')
 if kind>=4:need(required(rows,MILESTONE+hx(packet['slot'])+bytes((kind,)),64).hex()==row['event'],'GC2 milestone index changed original event')
 if kind==8:need(first_share>0 and all(any(bytes.fromhex(terms[k])) for k in ('close','consent','batch','selection','qualification')),'GC2 CERT lost prior publication')
 return {'payment':row,'sourceEvent':{'event':row['event'],'kind':kind,'source':point,'parent':parent,'marker':marker,**terms},
         'sourceRows':[refrow(key,raw),refrow(event_key,event)],
         'requiresSelectedSourceAndAcceptanceBlocks':True,'doesNotProveFinalAwardMoe3OrPosition':True}
def validate_source(candidate,wire):
 base=wire.validate_source(candidate);raw,reference=wire.public_file(PINS,100000)
 need(reference['sha256']==PINS_SHA,'GC2 source pins changed');pins=json.loads(raw)
 m=Path(candidate['manifest']['path']).read_bytes();need(sha(m)==candidate['manifest']['sha256'],'candidate manifest changed')
 manifest=json.loads(m)
 need(pins['schema']=='same-claim-native-gc2-worker-source-pins-v1'
      and all(manifest.get(k)==v for k,v in pins['files'].items()),'candidate GC2 native owners differ')
 return {'wire':base,'sources':reference,'candidateManifest':candidate['manifest'],
         'module':{'path':str(Path(__file__).resolve()),'sha256':sha(Path(__file__).read_bytes())}}
