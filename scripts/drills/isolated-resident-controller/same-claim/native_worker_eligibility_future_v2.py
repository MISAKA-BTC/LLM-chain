#!/opt/homebrew/bin/python3
"""Read-only evidence for exact native worker carriers across Common-TB1 cohorts.
Native journals, real same-parent Node1 proposal membership and eventual
native acceptance remain required. Python does not reimplement MLDSA or consensus admission.
"""
from __future__ import annotations
import hashlib,importlib.util,json,struct,sys
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
PACKETS=EV/'native_worker_packets_future_v1.py'
PACKETS_SHA='0720573c0be028dcc4fea57e989eeba07f796232855fe2417e552b68c0c01d1f'
PINS=EV/'native-worker-future-source-pins-v1.json'
PINS_SHA='d0e7d8d0ad19193b0f26a8d25ab810b1d94ff1e4981d3f6ca940d08173e5ccc5'
sys.path.insert(0,str(EV))
assert hashlib.sha256(PACKETS.read_bytes()).hexdigest()==PACKETS_SHA
_s=importlib.util.spec_from_file_location('future_native_packet_source',PACKETS)
k=importlib.util.module_from_spec(_s);_s.loader.exec_module(k)
need=k.need
COINBASE='01'+'00'*19
PRODUCER=EV/'native_worker_producer_policy_v1.py';PRODUCER_SHA='ebcd7e15b920c361afc734504b436a9d79a8d98bb9e92a251c85dfe6c25472bc'

def producer_policy():
 raw=PRODUCER.read_bytes();need(hashlib.sha256(raw).hexdigest()==PRODUCER_SHA,'native producer policy source changed')
 need(PRODUCER.is_absolute() and PRODUCER.is_file() and not PRODUCER.is_symlink()
      and PRODUCER.resolve(strict=True)==PRODUCER,'noncanonical native producer policy')
 spec=importlib.util.spec_from_file_location('native_worker_producer_admission_policy',PRODUCER)
 value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value);return value

def digest(raw):return hashlib.sha256(raw).hexdigest()
def json_digest(value):return digest(json.dumps(value,sort_keys=True,separators=(',',':')).encode())
def validate_source(candidate,wire):
 base=wire.validate_source(candidate);raw,reference=wire.public_file(PINS,100000)
 need(reference['sha256']==PINS_SHA,'future native source pins changed')
 pins=json.loads(raw);path=Path(candidate['manifest']['path']);manifest_raw=path.read_bytes()
 need(digest(manifest_raw)==candidate['manifest']['sha256'],'candidate source manifest changed')
 manifest=json.loads(manifest_raw)
 need(pins['schema']=='same-claim-native-worker-future-source-pins-v1'
      and all(manifest.get(name)==value for name,value in pins['files'].items()),'future native definitions differ from candidate')
 return {'wire':base,'sources':{'path':str(PINS),'sha256':PINS_SHA},
  'parser':{'path':str(PACKETS),'sha256':PACKETS_SHA},'candidateManifest':candidate['manifest']}

def exact_public(observed,group,relative,expected,wire):
 root=Path(group['journal']);path=root/relative
 raw,reference=wire.public_file(path,max(len(expected),1))
 need(raw==expected,'public native retained record differs: '+relative)
 inventory=observed['protected'].get(str(root),{})
 need(inventory.get(relative)=={'bytes':len(raw),'sha256':reference['sha256']},
      'native public record is not in the current protected inventory: '+relative)
 return reference

def native_view(callbacks,c,head,name,key):
 replies=callbacks['native_four'](c,head,'getPalwFenceSchedule',{'view':name,'key':key})
 need(len(replies)==4 and all(v==replies[0] for v in replies),'four native source views differ')
 value=replies[0];need(value['available'],'native view unavailable: '+name)
 return replies,value,json.loads(value['viewJson'])

def public_source(callbacks,c,head):
 source=callbacks['public_rows'](c,head);rows=source['rows'];proofs=source['fourProofs']
 need(source['checkpoint']==head and source['committedState']=={
  'point':head['parent'],'root':head['palwCommitment'],'committedBy':head['block']},'public parent-state commitment differs')
 need(len(proofs)==4 and all(p==proofs[0] for p in proofs),'four authenticated public proofs differ')
 for p in proofs:
  need(p['available'] and p['collection']=='kernel-aux-v32' and p['blockHash']==head['block']
       and p['header']['hash']==head['block'] and p['header']['palwStateRoot']==head['palwCommitment'],
       'public proof belongs to another header/root')
 need(all(isinstance(a,bytes) and isinstance(b,bytes) for a,b in rows.items()),'decoded public row type differs')
 # The callback must verify native state preimage and canonical auxiliary root with
 # the pinned source reader. The header commits its parent state, never tip poststate.
 evidence={'checkpoint':head,'committedState':source['committedState'],
  'fourNativeProofSha256':[json_digest(p) for p in proofs],'retainedProof':source.get('proofReference'),
  'proofVerification':'pinned callback native state-preimage and canonical-aux-root verification',
  'doesNotClaimTipPoststate':True}
 return rows,evidence

def selected(callbacks,c,head,block):
 evidence,value=callbacks['selected_block'](c,head,block)
 need(len(evidence)==4 and all(v==evidence[0] for v in evidence),'four selected-source replies differ')
 need(value['header']['hash']==block and value['verboseData']['isChainBlock']
      and value['header']['blueScore']<=head['blue'],'source is not a native selected ancestor')
 return value,{'block':block,'fourReplies':evidence}

def chain(callbacks,c,head,start,accepted=False):
 replies=callbacks['native_four'](c,head,'getVirtualChainFromBlock',
  {'startHash':start,'includeAcceptedTransactionIds':accepted})
 need(len(replies)==4 and all(v==replies[0] for v in replies),'four selected paths differ')
 value=replies[0];added=value['addedChainBlockHashes']
 need(not value['removedChainBlockHashes'] and len(added)<=256 and len(set(added))==len(added)
      and ((not added and start==head['block']) or (added and added[-1]==head['block'])),
      'bounded selected-source ancestry unavailable')
 return value,{'start':start,'fourReplies':replies}

def duty(rows,assignment):
 key=b'TB1/common-service/v1/'+bytes.fromhex(assignment);raw=rows.get(key)
 need(raw is not None and len(raw)==552,'authenticated CommonServiceDuty unavailable')
 until,evidence,exposure=struct.unpack_from('<3Q',raw,528)
 need(until<=evidence and exposure>0,'native common duty extent differs')
 return {'seats':raw[:528],'serviceUntilExclusive':until,'evidenceUntilExclusive':evidence,
         'exposureSompi':exposure,'sourceRow':k.row_ref(key,raw)}

def successor_keys(rows,assignment,selected_seats,genesis):
 service=duty(rows,assignment);need(service['seats']==selected_seats,'successor duty differs from selected ROLE seats')
 commitments=[];sources=[]
 for seat in range(4):
  key=b'TB1/common-role/keys/v1/'+bytes.fromhex(assignment)+bytes([seat]);raw=rows.get(key)
  need(raw is not None and len(raw)==3045 and raw[:64].hex()==genesis and raw[64:128].hex()==assignment
       and raw[128:260]==selected_seats[132*seat:132*(seat+1)] and raw[260]==seat,
       'successor selected KEY06 material differs from duty/ROLE')
  commitments.append(k.h(b'MISAKA/TB1/successor-duty-keys/v1',raw[:64]+raw[260:261]+raw[128:260]+raw[261:]).hex())
  sources.append(k.row_ref(key,raw))
 return service,commitments,sources

def role_stage(scope,head,candidate,stage,service):
 first,end=k.role_window(scope,stage);end=min(end,service['serviceUntilExclusive'])
 need(first<=head['daa']<end and first<=candidate['daa']<end,'ROLE producer/current template lies outside original signed subwindow')
 return {'stage':stage,'fromDaa':first,'untilExclusiveDaa':end,'headDaa':head['daa'],'actualNextDaa':candidate['daa']}

def short_source(rows,cal,frozen,callbacks,c,head):
 key=b'TB1SFR01'+bytes.fromhex(cal['rounds'][2]['round']);raw=rows.get(key)
 need(raw is not None and len(raw)==192 and raw[64:128].hex()==frozen['block']
      and raw[128:192].hex()==frozen['freeze'],'selected short-freeze receipt unavailable or different')
 value,evidence=selected(callbacks,c,head,raw[:64].hex())
 return raw[:64].hex(),{'sourceRow':k.row_ref(key,raw),'selectedCertificate':evidence}

def batch_context(packet,frozen):
 need(all(v['freeze']==frozen['freeze'] and v['qualRoot']==frozen['qualRoot']
          and v['dealers']==frozen['qualifiedDealers'] for v in packet['rows']),
      'ROLE signed release rows differ from the actual qualified freeze')

def coinbase_marker(block,payload,wire):
 coins=[v for v in block['transactions'] if v['subnetworkId']==COINBASE]
 need(len(coins)==1,'selected release block lacks one coinbase')
 raw=wire.hexbytes(coins[0]['payload']);need(len(raw)>=19,'truncated native coinbase')
 start=19+raw[18];need(start<=len(raw),'coinbase script extends beyond payload');extra=raw[start:]
 if len(extra)!=64:
  need(len(extra)>=6 and extra[-4:]==b'PXA2','missing exact PALW marker prefix')
  size=int.from_bytes(extra[-6:-4],'little');need(size<=len(extra)-6,'invalid native anchor extent')
  body=extra[-6-size:-6];extra=extra[:-6-size]
  need(len(body)>=70 and body[0]==1 and 1<=body[1]<=8 and len(body)==70+64*body[1],
       'native selected anchor framing differs')
  # The selected native block already authenticated canonical Hash64 ordering,
  # closure and root; this extracts its marker without inventing another ordering.
 need(len(extra)==64 and extra==k.h(b'MISAKA/TB1/testnet12/release-batch/v1',payload),
      'selected release payload does not match its native coinbase marker')
 return extra.hex()

def batch_paid(callbacks,c,head,block,tx,wire):
 txid=wire.transaction_id(tx)
 if block==head['block']:
  replies=callbacks['native_four'](c,head,'getPalwAcceptanceReads',{'reserveBlocks':[],'outpoints':[txid+':0']})
  v=replies[0]
  need(len(replies)==4 and all(r==v for r in replies) and v['available'] and v['sink']==head['block']
       and len(v['outpoints'])==1 and v['outpoints'][0]['outpoint']==txid+':0' and v['outpoints'][0]['present'],
       'native virtual has not accepted the current-tip batch change')
  return {'kind':'native-virtual-change','txid':txid,'fourPeers':replies}
 history,evidence=chain(callbacks,c,head,block,True);added=history['addedChainBlockHashes']
 hits=[g['acceptingBlockHash'] for g in history['acceptedTransactionIds'] if txid in g['acceptedTransactionIds']]
 need(added and hits==[added[0]],'selected batch was not accepted exactly once by its immediate selected child')
 return {'kind':'native-selected-child-acceptance','txid':txid,'history':evidence}

def verify(c,observed,tx,entry,group,packet,wire,callbacks):
 head=observed['checkpoint'];scope=c['workerScope'];cal=scope['calendar'];stage=packet['stage'];ordinal=packet['purpose']
 clocks=observed['templateClocks'];need(len(clocks)==4 and all(v==clocks[0] for v in clocks),'actual four next-template clocks differ')
 candidate=clocks[0];need(candidate['blue']==head['blue']+1 and candidate['daa']>=head['daa'],'actual next template is not the direct source child')
 payload=wire.hexbytes(tx['payload']);need(packet['payloadSha256']==digest(payload),'packet parser bytes differ')
 native_admission=producer_policy().evidence(observed,tx,wire)
 result={'kind':'native-worker-future-source-evidence-v1','stage':stage,'point':head['block'],'candidateClock':candidate,
  'privateKeyReads':0,'signatures':0,'submissions':0,'localCryptographicSignatureVerification':False,
  'requiresExactNativeWorkerJournalAndProducerWitness':True,'nativeDomainSuccessInferred':False,
  'nativeProducerAdmission':native_admission,'fourProposalEqualityRequired':False,
  'independentNativeAdmissionPreview':False,'sourceRecords':[]}
 if stage=='joint-ready' or (ordinal in (0,1) and stage in ('freeze','batch','reference')):
  result['nativeReview']=callbacks['event_eligibility'](c,observed,tx,entry,group,packet)
  result['independentNativeAdmissionPreview']=stage!='joint-ready';return result
 rows,proof=public_source(callbacks,c,head);contract=k.contract_from_rows(rows,cal)
 need(contract==scope['nativeContract'],'current immutable contract differs from prepared scope')
 result.update(publicParentState=proof,contractSourceRows=contract['sourceRows'])
 root='common-tb1-'+cal['assignment']+'/'
 if stage=='ready':
  result['sourceRecords'].append(exact_public(observed,group,root+entry['packet'],payload,wire))
  reserved=f"reserved-ready-{packet['round']}-{packet['dealer']}-{packet['holder']}"
  result['sourceRecords'].append(exact_public(observed,group,root+reserved,payload[:212],wire))
  end,evidence=selected(callbacks,c,head,packet['endAnchor'])
  need(end['header']['blueScore']==cal['rounds'][ordinal]['blue'][3],'Ready end anchor differs from actual signed cut[3]')
  result['selectedEnd']=evidence
  result['nativeProducerChecks']=['selected CommonVssEpoch keys','native reconstructed transcript','retained ready reservation','MLDSA87 signature']
  return result
 service=duty(rows,cal['assignment']);result['currentDuty']=dict(service,seats=service['seats'].hex())
 if stage=='role-close':
  need(packet['terms']==contract['roleTerms'],'ROLE-freeze terms do not open the current signed policy')
  need(b'TB1CRF01'+bytes.fromhex(packet['round']) not in rows and b'TB1CRA01'+bytes.fromhex(packet['round']) not in rows,
       'ROLE freeze/result already committed')
  replies,value,detail=native_view(callbacks,c,head,'tb1-successor-ready','ROLE/selected')
  need(value['found'] and detail['selectedTip']==head['block'] and detail['roundRef']==packet['round']
       and detail['readyCut']==packet['readyCut'] and detail['dealerQuorumMet'] is True
       and len(detail['qualifiedDealers'])>=3,'native ROLE Ready quorum/cut differs')
  terms=packet['terms'];inventory,value,detail2=native_view(callbacks,c,head,'tb1-common-candidates',
       '/'.join([head['block'],str(terms['exposureSompi']),str(terms['maxCandidates'])]))
  need(value['found'] and value['nowDaa']==head['daa'] and detail2['point']==head['block']
       and detail2['commonRolesActive'] is True and detail2['exposureSompi']==terms['exposureSompi']
       and detail2['maxCandidates']==terms['maxCandidates'] and 4<=len(detail2['seats'])<=terms['maxCandidates'],
       'native funded ROLE candidate inventory differs')
  result.update(nativeReady=replies,nativeCandidates=inventory,nativeProducerChecks=['selected_role_ready_cut','CommonRoleFreeze::from_parent','exact close blue'])
  return result
 frozen=k.frozen_from_rows(rows,cal);result['roleFreeze']=frozen
 need(frozen['terms']==contract['roleTerms'],'retained ROLE freeze opens another policy')
 if stage in ('freeze','batch','role-reference','handover'):
  result['signedWindow']=role_stage(scope,head,candidate,stage,service)
 if stage=='freeze':
  need(packet['close']==frozen['block'] and packet['freeze']==frozen['freeze'],'short certificate names another ROLE freeze')
  source,evidence=selected(callbacks,c,head,frozen['block']);history,path=chain(callbacks,c,head,frozen['block'])
  need(source['header']['blueScore']==cal['rounds'][2]['blue'][5] and len(history['addedChainBlockHashes'])>=3
       and head['blue']-source['header']['blueScore']>=3 and head['daa']-source['header']['daaScore']>=1,
       'ROLE close lacks three actual selected edges and native DAA depth')
  result['sourceRecords'].append(exact_public(observed,group,root+entry['packet'],payload,wire))
  for i,seat in enumerate(packet['signers']):
   vote=payload[393+i*4628:393+(i+1)*4628]
   result['sourceRecords'].append(exact_public(observed,group,root+f"freeze-vote-{packet['round']}-{seat}",vote,wire))
  result.update(selectedClose=evidence,selectedDepth=path,nativeProducerChecks=['native close reconstruction','three old-key signatures','selected ancestry and depth'])
  return result
 if stage=='batch':
  batch_context(packet,frozen);certificate,short=short_source(rows,cal,frozen,callbacks,c,head)
  result['shortCertificate']=short
  need(len(packet['rows'])==3,'ordinary native batch producer retains exactly three canonical holders')
  seats=bytes(v['holder'] for v in packet['rows'])
  result['sourceRecords'].append(exact_public(observed,group,root+f"release-batch-{packet['round']}.seats",seats,wire))
  for row in packet['rows']:
   locator=f"common-role-release-{packet['round']}-{frozen['block']}-{row['holder']}"
   name='release-packet-'+hashlib.blake2b(locator.encode(),digest_size=64).hexdigest()
   result['sourceRecords'].append(exact_public(observed,group,root+name,bytes.fromhex(row['signedPacketHex']),wire))
  result['nativeProducerChecks']=['native signed release assembly','qualified dealers and interpolation','selected short certificate'];return result
 if stage=='role-reference':
  need(packet['readyCut']==frozen['readyCut'],'ROLE reference changes the frozen Ready cut')
  batch,evidence=selected(callbacks,c,head,packet['batch'])
  matches=[t for t in batch['transactions'] if t['subnetworkId']==wire.LIFECYCLE and t['payload'].startswith(b'TB1REL03'.hex())]
  need(len(matches)==1,'ROLE reference must select one native release batch')
  chosen=matches[0];decoded=k.release_rows(wire.hexbytes(chosen['payload']),packet['round'])
  batch_context({'rows':decoded},frozen);certificate,short=short_source(rows,cal,frozen,callbacks,c,head)
  prior=batch['verboseData']['selectedParentHash'];history,path=chain(callbacks,c,head,certificate)
  need(prior==certificate or prior in history['addedChainBlockHashes'],'short certificate is not selected before the batch parent')
  result.update(selectedBatch=evidence,shortCertificate=short,shortAncestry=path,
    marker=coinbase_marker(batch,wire.hexbytes(chosen['payload']),wire),paidBatch=batch_paid(callbacks,c,head,packet['batch'],chosen,wire),
    nativeProducerChecks=['native reopened ROLE release','accepted batch fee','selected short certificate']);return result
 selected_role=k.selected_from_rows(rows,cal,frozen);result['selectedRole']=selected_role
 successor,keys,keyrows=successor_keys(rows,frozen['freeze'],bytes.fromhex(selected_role['seatsHex']),head['genesis'])
 result['successorDuty']=dict(successor,seats=successor['seats'].hex());result['successorKeyRows']=keyrows
 if stage=='handover':
  result['sourceRecords'].append(exact_public(observed,group,'handover-'+head['genesis']+'/'+entry['packet'],payload,wire))
  replies,value,detail=native_view(callbacks,c,head,'tb1-handover-preview',head['block']+'/'+payload.hex())
  need(value['found'] and value['nowDaa']==head['daa'] and detail['point']==head['block']
       and isinstance(detail['successorAuthority'],str) and len(bytes.fromhex(detail['successorAuthority']))==64,
       'native predecessor signatures/successor allocation preview refused')
  result.update(nativeHandoverPreview=replies,successorAuthority=detail['successorAuthority'],independentNativeAdmissionPreview=True)
  return result
 need(stage=='epoch-start','unknown future duty stage')
 edge_key=b'TB1CES01'+bytes.fromhex(cal['authority']);edge=rows.get(edge_key)
 need(edge is not None and len(edge)==192 and edge[:64].hex()==frozen['freeze'],'native accepted successor edge unavailable')
 authority=edge[64:128];certificate_block=edge[128:192].hex()
 need(rows.get(b'TB1COA01'+edge[:64])==authority,'native successor authority differs from edge')
 key=b'TB1CCP01'+edge[:64];raw=rows.get(key)
 need(raw is not None and len(raw)==15144 and struct.unpack_from('<I',raw)[0]==15140,'fixed native retained HCR statement/certificate unavailable')
 statement=raw[4:852];certificate=raw[852:]
 need(certificate[:8]==b'TB1HCR01' and certificate[8:408]==payload[72:]
      and statement[:64].hex()==head['genesis'] and statement[64:128].hex()==scope['stageReservation']['policy']
      and statement[128:192].hex()==cal['authority'] and statement[192:256].hex()==cal['assignment']
      and statement[256:320].hex()==packet['round'] and statement[320:384].hex()==frozen['freeze']
      and statement[384:448].hex()==selected_role['marker'] and struct.unpack_from('<Q',statement,448)[0]==cal['epoch']+1
      and [statement[456+64*i:520+64*i].hex() for i in range(4)]==keys
      and statement[776:840].hex()==packet['opening']['commitment']
      and struct.unpack_from('<Q',statement,840)[0]==min(cal['rounds'][2]['deadlineExclusiveDaa'],service['serviceUntilExclusive'])
      and k.h(b'MISAKA/TB1/common-duty/cohort-identity/v1',statement)==authority,
      'CHO differs from accepted predecessor certificate, keys, schedule or identity')
 old_end=max(r['deadlineExclusiveDaa'] for r in cal['rounds']);terms=frozen['terms']
 need(candidate['daa']>=max(old_end,terms['serviceFromDaa']) and candidate['daa']<terms['serviceUntilExclusive']
      and all(r['blue'][0]>=candidate['blue']+2 and candidate['daa']<r['releaseFromDaa'] for r in packet['opening']['rounds']),
      'CHO would overlap old duties or miss the new signed service/VSS start')
 block,evidence=selected(callbacks,c,head,certificate_block)
 need(any(t['subnetworkId']==wire.LIFECYCLE and t['payload']==certificate.hex() for t in block['transactions']),
      'selected native HCR body differs from retained certificate')
 result.update(acceptedHandover=evidence,successorEdge=k.row_ref(edge_key,edge),retainedCertificate=k.row_ref(key,raw),
  successorAuthority=authority.hex(),nativeProducerChecks=['Statement::certified_opening','Handover::open','successor Allocation::check'],
  requiredNativeAcceptance='CHO selected fold and actual successor handover row must be observed; no success inferred here')
 return result
