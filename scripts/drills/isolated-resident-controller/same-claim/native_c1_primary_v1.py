#!/opt/homebrew/bin/python3
"""Exact public C1 ordinary-carrier binding; no key, signing or native transport.

This module verifies retained bytes and references. Certificate framing is only a
transport projection; native quorum/signature/assignment/window admission and
selected acceptance remain mandatory in the separately pinned controller.
"""
from __future__ import annotations
import copy,hashlib,json,re
from pathlib import Path

E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=E.parent/'mac-devnet-short-court-rolling-three'
COMMIT='a614342e3e1f9f6b894407ab6ae8c76de5f4040a'
SOURCES={
 'kaspad/src/palw_tb1_holder/successor_exchange/funding.rs':'249c8d3dc97594d39dbd52adbb544e894c77a327a02044c0d14a8b5a96e7ee57',
 'kaspad/src/palw_tb1_holder/successor_exchange/gc2/c1.rs':'c236faa61696d208eec234aa6781d6b2de44daa2be53fb39ebf1673b6677ad66',
 'consensus/core/src/palw_gc2/certificate.rs':'890fe1497c49dd833d8474c3c78a7180e9d8811f9084ecc73d2a711c8e4a5664',
 'consensus/core/src/palw_state_v2/gc2_dealer_publication/c1_registration.rs':'1c4566c0c5b4ac77a096ead9a6e4fba8613db10ccde7e6532a6fb5f9f4252f9c',
 'consensus/core/src/palw_state_v2/gc2_original_receipt/source.rs':'08e6c9638056ddaed19a04f2ec81c8959f06a02a0246c1a5d932afb4e3685402',
}
NAME='gc2-panel-c1.packet'
AUTHORITY_SCHEMA='same-claim-native-c1-ordinary-authority-v1'
AUTHORITY_KEYS={'schema','helper','candidate','runtimeContext','workerScope','source','installedGroup','job',
 'originalStage','originalObserverReceipt','fundingReceipt','fundingGrant','signedJournal','frame',
 'coin','feeSompi','maximumFeeSompi','nativeFeeReview','selectedOriginalAtPreparation'}

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def ref(path):return {'path':str(path),'sha256':sha(path)}
def checked(item):
 need(type(item) is dict and set(item)=={'path','sha256'} and type(item['path']) is str
      and type(item['sha256']) is str and re.fullmatch('[0-9a-f]{64}',item['sha256']),'exact public reference required')
 p=Path(item['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p
      and sha(p)==item['sha256'],'changed or noncanonical public reference')
 return p
def strict_pairs(rows):
 value={}
 for key,item in rows:need(key not in value,'duplicate public JSON field');value[key]=item
 return value
def read(path):
 p=Path(path);need(p.stat().st_size<=16<<20,'public JSON bound exceeded')
 return json.loads(p.read_bytes(),object_pairs_hook=strict_pairs,
  parse_constant=lambda _:need(False,'non-finite public JSON value'))
def same(left,right):
 return json.dumps(left,sort_keys=True,separators=(',',':'))==json.dumps(right,sort_keys=True,separators=(',',':'))
def token(point):return point['transactionId']+':'+str(point['index'])

def validate_source(candidate):
 need(candidate['commit']==COMMIT,'C1 reader is bound to the actual retained a614 native source')
 manifest=read(checked(candidate['manifest']))
 need(all(manifest.get(path)==digest for path,digest in SOURCES.items()),'C1 candidate source differs from audited native definitions')
 return {'reader':ref(Path(__file__).resolve()),'commit':COMMIT,'candidateManifest':candidate['manifest'],'files':SOURCES,
  'localSignatureVerification':False,'localQuorumOrAdmissionVerification':False}

def frame_projection(raw,profile,claim,w):
 need(type(raw) is bytes and 268<=len(raw)<=w.MAX_BYTES,'bounded native C1 frame required')
 need(raw[:8]==b'MSKGC2C1' and raw[8:10]==b'\x01\x00','unknown C1 envelope magic/version')
 ids=[raw[10+64*i:74+64*i].hex() for i in range(4)]
 for value in (profile,claim,*ids):need(w.hexbytes(value,64)!=bytes(64),'zero native C1 scope identity')
 need(ids[0]==profile and ids[1]==claim,'C1 frame differs from actual P2 profile or selected Original')
 count=int.from_bytes(raw[266:268],'little');vote_bytes=64+w.SIG
 need(count>0 and len(raw)==268+count*vote_bytes,'C1 vote vector framing differs')
 panels=[raw[268+i*vote_bytes:332+i*vote_bytes].hex() for i in range(count)]
 need(all(value!='00'*64 for value in panels) and all(a<b for a,b in zip(panels,panels[1:])),
      'C1 Panel IDs must be nonzero, unique and in native order')
 state=hashlib.blake2b(digest_size=32)
 state.update(b'MISAKA/PALW/local/p2-outbox/v1')
 for value in ids[1:]:state.update(bytes.fromhex(value))
 return {'profile':ids[0],'original':ids[1],'selection':ids[2],'seedCertificate':ids[3],
  'voterIds':panels,'voteCount':count,'frameSha256':hashlib.sha256(raw).hexdigest(),'frameBytes':len(raw),
  'retainedFilename':'gc2-panel-c1-'+state.hexdigest()+'.borsh',
  'syntaxOnly':True,'nativeProfileLimitThresholdAndSignaturesStillRequired':True}

def checkpoint10(value,w):
 fields={'block','parent','blue','daa','genesis','params','schedule','palwCommitment','utxoCommitment','parentStateRoot'}
 need(type(value) is dict and set(value)==fields,'exact native runtime10 checkpoint required')
 for name in ('blue','daa'):w.integer(value[name],64)
 for name in fields-{'blue','daa'}:w.hexbytes(value[name],32 if name in ('params','schedule') else 64)
 need(value['parentStateRoot']==value['palwCommitment'],'native runtime alias differs from header commitment')

def fee_review_binding(authority,transaction,w):
 report=read(checked(authority['nativeFeeReview']));head=authority['source'];checkpoint10(head,w)
 need(report['schema']=='same-claim-native-c1-fee-preflight-v1'
      and all(same(report[k],authority[k]) for k in ('candidate','runtimeContext','workerScope','source'))
      and same(report['transaction'],transaction) and type(report['feeSompi']) is int
      and report['feeSompi']==authority['feeSompi'],'C1 fee review differs from exact source, transaction or amount')
 captures=[read(checked(report[name])) for name in ('before','after')]
 for value in captures:
  checkpoint10(value['checkpoint'],w)
  need(same(value['checkpoint'],head) and value['permitAbsent'] is True,'C1 preflight runtime source moved or permit appeared')
 need(all(same(captures[0][key],captures[1][key]) for key in ('checkpoint','clockSha256','processes','nodes')),
      'C1 preflight source, clock, processes or pending changed')
 nodes=captures[0]['nodes'];rows=report['fourPeers']
 need(type(nodes) is list and len(nodes)==4 and [v['node'] for v in nodes]==[1,2,3,4]
      and all(type(v['node']) is int for v in nodes) and len({v['peerId'] for v in nodes})==4,
      'four distinct authenticated C1 source peers required')
 need(type(rows) is list and len(rows)==4 and [v['node'] for v in rows]==[1,2,3,4]
      and all(type(v['node']) is int for v in rows),'four exact C1 fee reads required')
 point=token(authority['coin']['outpoint']);output=transaction['id']+':0';observed=[]
 for row,node in zip(rows,nodes,strict=True):
  info=row['info'];status=row['status'];dag=row['before'];backing=row['backing']
  need(same(dag,row['after']) and dag['sink']==head['block'] and type(dag['virtualDaaScore']) is int
       and dag['virtualDaaScore']==node['virtualDaa'],'C1 native read parent or virtual clock moved')
  need(info['isSynced'] is True and info['p2pId']==node['peerId']
       and type(status) is dict and status['pruningImportStable'] is True and status['importSessionAvailable'] is True
       and status['genesisHash']==head['genesis'] and status['consensusParamsId']==head['params']
       and status['consensusScheduleId']==head['schedule'],'C1 native peer readiness or profile identity differs')
  pool={}
  for entry in row['mempool']['mempoolEntries']:
   need(type(entry) is dict and entry.get('is_orphan') is False,'C1 preflight requires native snake-case non-orphan entries')
   tx=w.core(entry['transaction']);w.encode(tx);w.integer(entry['fee'],64)
   need(tx['id'] not in pool,'duplicate native mempool ID');pool[tx['id']]={'transaction':tx,'fee':entry['fee']}
  need(transaction['id'] in pool and same(pool[transaction['id']]['transaction'],transaction)
       and pool[transaction['id']]['fee']==authority['feeSompi'],'C1 four-peer signed body or exact native fee differs')
  need(backing['available'] is True and backing['sink']==head['block']
       and type(backing['virtualDaa']) is int and backing['virtualDaa']==dag['virtualDaaScore']
       and type(backing['outpoints']) is list and len(backing['outpoints'])==2,
       'C1 native backing source differs')
  reads={}
  for value in backing['outpoints']:
   need(value['outpoint'] not in reads,'duplicate native C1 backing point');reads[value['outpoint']]=value
  need(set(reads)=={point,output} and reads[point]['present'] is True and reads[output]['present'] is False,
       'C1 original ordinary input missing or output already accepted')
  public=[v for v in row['publicUtxos'] if token(v['outpoint'])==point]
  need(len(public)==1 and same(public[0],authority['coin']),'C1 actual public input differs from original allocation')
  u=public[0]['utxoEntry'];native=reads[point]
  need(type(native['amount']) is int and type(native['blockDaaScore']) is int
       and type(native['scriptVersion']) is int and native['isCoinbase'] is False
       and native['amount']==u['amount'] and native['blockDaaScore']==u['blockDaaScore']
       and f"{native['scriptVersion']:04x}"+native['scriptHex']==u['scriptPublicKey'],
       'C1 public/native ordinary coin differs')
  observed.append({'pool':pool,'backing':backing,'coin':public[0]})
 need(all(same(v,observed[0]) for v in observed),'four native C1 funding/mempool observations differ')
 return {'source':head,'nativeFeeReview':authority['nativeFeeReview'],'peerIds':[v['peerId'] for v in nodes],
  'txid':transaction['id'],'feeSompi':authority['feeSompi'],'nativeSelectedAcceptanceStillRequired':True}

def funding_binding(job_ref,installed,w):
 job_path=checked(job_ref);job=read(job_path)
 need(job_path.name=='job.json' and job_path.is_relative_to(E)
      and installed['installation']['job']==job_ref,'C1 job differs from actual installed GC2 job')
 w.integer(job['slot'],64);w.integer(job['attempt'],64)
 receipt_ref=job['fundingReceipt'];receipt=read(checked(receipt_ref));grant_ref=ref(job_path.parent/'ordinaryC1-funding.json')
 grant=read(checked(grant_ref));row=receipt['gc2']['ordinaryC1'];coin=row['coin'];w.point(coin['outpoint']);w.utxo(coin['utxoEntry'])
 need(receipt['schema']=='actual-selected-attempt-funding-receipt-v1' and receipt['genesis']==job['genesis']
      and type(receipt['attempt']) is int and receipt['attempt']==job['attempt']
      and type(receipt['slot']) is int and receipt['slot']==job['slot'],'C1 physical funding receipt changes exact job')
 need(type(row['feeCap']) is int and row['feeCap']==700000 and coin['utxoEntry']['isCoinbase'] is False,
      'C1 keeps its original ordinary coin and 700000 sompi cap')
 expected={'point':coin['outpoint'],'output':{'value':coin['utxoEntry']['amount'],'scriptPublicKey':coin['utxoEntry']['scriptPublicKey']},
  'accepting_daa':coin['utxoEntry']['blockDaaScore'],'payer_seed':row['payerSeed'],'fee_cap':row['feeCap']}
 need(same(grant,expected),'C1 native funding grant differs from original physical allocation')
 checked(row['sourceEvidence']);checked(receipt['sourceEvidence'])
 all_rows=[v for rows in receipt['fees'].values() for v in rows]+receipt['panelEnrollment']+list(receipt['gc2'].values())+receipt['supplier']['responseCoins']
 points=[]
 for item in all_rows:w.point(item['coin']['outpoint']);points.append(token(item['coin']['outpoint']))
 need(len(points)==len(set(points)) and points.count(token(coin['outpoint']))==1,'C1 ordinary input overlaps another original allocation')
 need(type(installed['node']) is int and installed['node']==2 and installed['c1Excluded'] is True
      and len(installed['entries'])==165 and installed['journal']==str(F/'node-2/journal'),
      'C1 is separate from the actual node-2 165 native service routes')
 fee_path=checked(installed['plan']);need(fee_path==F/'node-2/journal/common-fees-next.json','C1 installed fee-plan path differs')
 fee=read(fee_path);slot=installed['contract']['slot'];w.hexbytes(slot,64)
 entries=[v for v in fee['entries'] if v['assignment']==slot and v['packet']==NAME]
 need(fee['genesis']==job['genesis'] and type(fee['maximum_fee_sompi']) is int and fee['maximum_fee_sompi']==700000
      and len(entries)==1 and set(entries[0])=={'assignment','packet','outpoint'}
      and entries[0]['outpoint']==token(coin['outpoint']),'C1 actual installed alias differs from original ordinary grant')
 need(all(v['packet']!=NAME and v['outpoint']=='gc2-reservation' for v in installed['entries']),
      'C1 must not enter the 165 reservation route set')
 need(coin['address']==installed['payerAddress'] and coin['utxoEntry']['scriptPublicKey']==installed['payerScriptPublicKey'],
      'C1 payer differs from actual installed sponsor')
 return {'job':job,'receipt':receipt_ref,'grant':grant_ref,'coin':coin,
  'entry':dict(entries[0],node=2,maximumFeeSompi=700000),'journal':installed['journal']}

def bind_authority(authority,spec,observer_scope,w,q,paid):
 need(type(authority) is dict and set(authority)==AUTHORITY_KEYS and authority['schema']==AUTHORITY_SCHEMA,
      'exact native C1 authority record required')
 need(type(spec) is dict and set(spec)=={'stage','observerReceipt','job','kind','claim'} and spec['kind']=='ordinary-c1'
      and spec['job']==authority['job'] and spec['observerReceipt']==authority['originalObserverReceipt'],
      'one exact C1 ordinary group and its native Original publisher required')
 for name in ('helper','candidate','runtimeContext','workerScope','job','originalStage','originalObserverReceipt',
              'fundingReceipt','fundingGrant','signedJournal','frame','nativeFeeReview'):checked(authority[name])
 worker=read(checked(authority['workerScope']));installed=authority['installedGroup']
 need(worker['schema']=='same-claim-native-worker-gc2-scope-v1' and worker['candidate']==authority['candidate']
      and worker['runtimeContext']==authority['runtimeContext'] and worker['gc2Groups']==[installed]
      and same(worker['source'],authority['source']),'C1 authority changes actual prepared GC2 scope')
 binding=funding_binding(authority['job'],installed,w);job=binding['job']
 need(authority['fundingReceipt']==binding['receipt'] and authority['fundingGrant']==binding['grant']
      and same(authority['coin'],binding['coin']),'C1 authority changes original physical grant or public coin')
 original_spec={'stage':authority['originalStage'],'observerReceipt':authority['originalObserverReceipt'],
  'job':authority['job'],'kind':'original','claim':spec['claim']}
 original=paid.group_binding(original_spec,observer_scope,w,q);parsed=original['projection']
 need(parsed['kind']=='original' and parsed['genesis']==job['genesis']==authority['source']['genesis']
      and parsed['claim']==spec['claim'] and parsed['job']['slot']==job['slot'],
      'C1 differs from retained exact native Original/job')
 signed_path=checked(authority['signedJournal']);raw,_=w.public_file(signed_path,w.MAX_BYTES)
 tx=w.signed_record(raw);proof=w.verify_journal(tx,authority['source'],binding['entry'],binding['coin'],
  installed['payerScriptPublicKey'],binding['journal'])
 need({name:proof['journal'][0][name] for name in ('path','sha256')}==authority['signedJournal'],
      'C1 native signed action journal path or bytes differ')
 need(type(authority['feeSompi']) is int and type(authority['maximumFeeSompi']) is int
      and proof['feeSompi']==authority['feeSompi'] and 0<authority['feeSompi']<=authority['maximumFeeSompi']<=700000,
      'C1 fee exceeds exact native amount or original cap')
 payload=w.hexbytes(tx['payload']);frame=frame_projection(payload,installed['contract']['protocolProfile'],parsed['claim'],w)
 frame_path=checked(authority['frame']);need(frame_path==Path(binding['journal'])/frame['retainedFilename']
      and frame_path.read_bytes()==payload,'C1 signed payload differs from native retained quorum frame')
 need(type(job['expiry']) is int and 0<job['expiry']<2**64,'C1 original signed deadline required')
 fee_proof=fee_review_binding(authority,tx,w)
 projection={'kind':'ordinary-c1','claim':parsed['claim'],'genesis':parsed['genesis'],'transactionIds':[tx['id']],
  'transactions':[tx],'deadlineExclusiveDaa':job['expiry'],'marker':None,'job':parsed['job'],'frame':frame}
 return {'spec':spec,'observerScope':observer_scope,'projection':projection,'job':job,'observer':original['observer'],
  'original':{'stage':authority['originalStage'],'projection':parsed},'authority':authority,'journal':proof,'feeReview':fee_proof}

def group_binding(spec,observer_scope,w,q,paid):
 return bind_authority(read(checked(spec['stage'])),spec,observer_scope,w,q,paid)

def scope_binding(c,group):
 a=group['authority'];installed=a['installedGroup'];slot=installed['contract']['slot']
 need(c['candidate']==a['candidate'] and c['contextRef']==a['runtimeContext']
      and c['gc2Groups'].get(slot)==installed and group['spec']['job']==installed['installation']['job'],
      'C1 current runtime changes exact installed job/reservation or original candidate')
 point=token(a['coin']['outpoint']);need(point not in c['workerEntries'],'C1 ordinary input overlaps a TB1 duty fee')

def verify_new_group(c,p,h,w,q,paid):
 if p['group'] is None:return
 need(not h['groups'] and not h['intents'],'one C1 ordinary carrier per bounded operation lineage')
 group=group_binding(p['group'],p['observerScope'],w,q,paid);scope_binding(c,group)
 parsed=group['projection'];a=group['authority'];txid=parsed['transactionIds'][0]
 need(len(p['transactions'])==1 and p['transactions'][0]['txid']==txid,'C1 plan must contain its one exact native carrier')
 intent=p['transactions'][0]
 required=[p['group']['stage'],p['group']['observerReceipt'],p['group']['job'],a['originalStage'],a['frame'],a['nativeFeeReview']]
 need(intent['kind']=='native-ordinary-c1' and type(intent['feeSompi']) is int and intent['feeSompi']==a['feeSompi']
      and all(r in intent['publicEvidence'] for r in required),'C1 primary intent loses its exact native bytes, original or fee evidence')
 h['intents'][txid]=intent;h['groups'].append(group)

def group_gate(c,g,b,w,q,observed,groups,authorizations,included,paid):
 need(len(groups)==1,'one immutable C1 group required');group=groups[0];scope_binding(c,group)
 parsed=group['projection'];txid=parsed['transactionIds'][0];pool=observed['nodes'][0]['pool'];selected=observed['selectedTransactions']
 if txid in included:
  need(txid not in pool,'accepted C1 carrier reappeared');return []
 need(txid in pool and dict(pool[txid],id=txid)==parsed['transactions'][0],
      'C1 disappeared or native mempool changed retained signed bytes')
 clock=observed['templateClocks'][0]
 need(type(clock['daa']) is int and clock['daa']<group['job']['expiry'],'C1 reaches original signed job deadline')
 proof=paid.selected_original_binding(c,g,w,observed,group)
 need(proof['claim']==parsed['claim'] and proof['deadlineExclusiveDaa']==group['job']['expiry'],
      'C1 no longer binds the actual selected Original')
 descriptor={'stage':group['spec']['stage'],'kind':'ordinary-c1','ids':[txid]}
 witness=c['producerPolicy'].group_evidence(observed,descriptor,w)
 authority=authorizations.get(txid)
 need(type(authority) is dict and authority.get('kind')=='reviewed-paid-primary'
      and authority.get('group')==descriptor and authority.get('nativeProducerAdmission')==witness,
      'C1 needs its exact current native full-packet primary witness')
 report=dict(descriptor,claim=parsed['claim'],selectedInAnchorProposal=txid in selected,
  selectedOriginalBinding=proof,ordinaryC1NotAReservationRoute=True,frame=parsed['frame'],
  immutableJobAssignment=group['job']['assignment'],currentWorkerAssignment=c['workerScope']['calendar']['assignment'],
  nativeReview={'expectedMarker':None,'candidateClock':clock,'nativeProducerAdmission':witness,
   'semanticGate':'complete same-parent Node1 ordinary native proposal; actual selected C1 admission remains required'})
 if txid in selected:
  need(dict(selected[txid],id=txid)==parsed['transactions'][0], 'native selected C1 differs from retained bytes')
 return [report]
