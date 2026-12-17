#!/opt/homebrew/bin/python3
"""Read-only bounded scope for native current-cohort EXEC/PANEL/ROLE/HCR/CHO carriers.
A pending explicitly submitted ordinary transaction is allowed during preparation.
No scope grants permission to sign, submit, restart, or enable local paid packets.
"""
from __future__ import annotations
import argparse,fcntl,hashlib,importlib.util,json,os,sys
from contextlib import ExitStack
from pathlib import Path
EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=EV.parent/'mac-devnet-short-court-rolling-three'
OWNER=EV/'restart_same_claim_gc2_v2.py';OWNER_SHA='4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'
WIRE=EV/'native_worker_wire.py';WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
PACKETS=EV/'native_worker_packets_future_v1.py';PACKETS_SHA='0720573c0be028dcc4fea57e989eeba07f796232855fe2417e552b68c0c01d1f'
ELIGIBILITY=EV/'native_worker_eligibility_future_v2.py';ELIGIBILITY_SHA='b214b601a996b64f30fe10dbd9a24065f651760f9429c1919a5378cee4a2f354'
PRODUCER=EV/'native_worker_producer_policy_v1.py';PRODUCER_SHA='ebcd7e15b920c361afc734504b436a9d79a8d98bb9e92a251c85dfe6c25472bc'
READER=EV/'same_claim_orchestrator.py';READER_SHA='b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8'
COHORT=EV/'same_claim_cohorts.py';COHORT_SHA='3321ecb02222e04fba01e69d17ff8b9d29da918c12ee18721e7d78bad856f333'
def need(ok,text):
 if not ok:raise RuntimeError(text)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def load(p):return json.loads(Path(p).read_bytes())
def checked(v):
 need(set(v)=={'path','sha256'},'exact ref required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical ref')
 return p
def save(p,v):
 with p.open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module(path,digest,name):
 checked({'path':str(path),'sha256':digest});spec=importlib.util.spec_from_file_location(name,path)
 m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def token(p):return p['transactionId']+':'+str(p['index'])

def authenticated_rows(proofs,head,reader):
 """Verify each retained raw RPC proof using the exact native source decoder."""
 need(len(proofs)==4 and head['parentStateRoot']==head['palwCommitment'],'four exact parent-state proofs required')
 class ProofPeer:
  def __init__(self,value):self.value=value
  def call(self,method,args):
   need(method=='getPalwStateProof' and args=={'blockHash':head['block'],'collection':'kernel-aux-v32'},'unexpected proof-reader request')
   return self.value
 decoded=[]
 for proof in proofs:
  need(proof['available'] and proof['blockHash']==head['block'] and proof['collection']=='kernel-aux-v32'
       and proof['header']['hash']==head['block'] and proof['header']['palwStateRoot']==head['palwCommitment'],
       'public proof header/collection/root differs')
  decoded.append(reader.read_rows(ProofPeer(proof),head))
 need(all(v==decoded[0] for v in decoded) and all(p==proofs[0] for p in proofs),'four canonical public source proofs differ')
 return decoded[0]

def certified_successor_opening(rows,head,cal,contract,stage,packets,eligibility):
 """Return only an actually retained accepted HCR opening; no default forecast."""
 edge_key=b'TB1CES01'+bytes.fromhex(cal['authority']);edge=rows.get(edge_key)
 if edge is None:return None
 need(len(edge)==192,'native successor edge framing differs')
 frozen=packets.frozen_from_rows(rows,cal);selected=packets.selected_from_rows(rows,cal,frozen)
 need(frozen['terms']==contract['roleTerms'] and edge[:64].hex()==frozen['freeze']
      and rows.get(b'TB1COA01'+edge[:64])==edge[64:128],'accepted HCR edge/ROLE authority differs')
 service,keys,keyrows=eligibility.successor_keys(rows,frozen['freeze'],bytes.fromhex(selected['seatsHex']),head['genesis'])
 current=eligibility.duty(rows,cal['assignment']);key=b'TB1CCP01'+edge[:64];raw=rows.get(key)
 need(raw is not None and len(raw)==15144 and int.from_bytes(raw[:4],'little')==15140,'accepted native HCR certificate unavailable')
 statement,certificate=raw[4:852],raw[852:]
 need(certificate[:8]==b'TB1HCR01','accepted HCR tag differs');opening=packets.decode_opening(certificate[8:408])
 need(statement[:64].hex()==head['genesis'] and statement[64:128].hex()==stage['policy']
      and statement[128:192].hex()==cal['authority'] and statement[192:256].hex()==cal['assignment']
      and statement[256:320].hex()==cal['rounds'][2]['round'] and statement[320:384]==edge[:64]
      and statement[384:448].hex()==selected['marker'] and int.from_bytes(statement[448:456],'little')==cal['epoch']+1
      and [statement[456+64*i:520+64*i].hex() for i in range(4)]==keys
      and statement[776:840].hex()==opening['commitment']
      and int.from_bytes(statement[840:848],'little')==min(cal['rounds'][2]['deadlineExclusiveDaa'],current['serviceUntilExclusive'])
      and packets.h(b'MISAKA/TB1/common-duty/cohort-identity/v1',statement)==edge[64:128],
      'retained certified opening differs from native predecessor/keys/duty/authority')
 return {'assignment':frozen['freeze'],'authority':edge[64:128].hex(),'epoch':cal['epoch']+1,
  'certificateBlock':edge[128:192].hex(),'opening':opening,
  'firstVssStartBlue':min(r['blue'][0] for r in opening['rounds']),
  'firstReleaseFromDaa':min(r['releaseFromDaa'] for r in opening['rounds']),
  'serviceFromDaa':frozen['terms']['serviceFromDaa'],'serviceUntilExclusive':service['serviceUntilExclusive'],
  'sourceRows':[packets.row_ref(edge_key,edge),packets.row_ref(key,raw),*keyrows]}

def boundary_scope(head,cal,contract,before_blue,before_daa,certified):
 need(all(type(v) is int and 0<=v<(1<<64) for v in (before_blue,before_daa))
      and head['blue']<before_blue and head['daa']<before_daa,'explicit finite future bounds required')
 need(before_daa<=contract['roleTerms']['serviceUntilExclusive'],'scope exceeds original signed successor duty')
 late=before_blue>max(r['blue'][5] for r in cal['rounds']) or before_daa>max(r['deadlineExclusiveDaa'] for r in cal['rounds'])
 if certified is not None:
  need(before_blue<=certified['firstVssStartBlue'] and before_daa<=certified['firstReleaseFromDaa'],
       'scope must stop before actual certified next VSS/release')
 return {'schema':'same-claim-native-worker-successor-boundary-v1',
  'lateBoundaryRequiresPerEdgeCertifiedOpeningGuard':late,
  'certifiedSuccessorAtPreparation':certified,'maximumSelectedChildrenAfterCho':2,
  'stopBeforeActualNextCertifiedFirstVss':True,'successorWorkerDutiesAuthorized':False,
  'noDefaultOpeningUsedAsAuthority':True,'noDaaToBlueConversion':True,
  'preparationBoundsAreNotCrossingPermission':True,
  'requiredPerEdgeChecks':['current four-node native template clocks and committed parent state',
   'exact ROLE close cannot be passed without the reviewed native freeze carrier',
   'before CHO: accepted native HCR opening and all original service/VSS bounds',
   'after CHO: at most two ordinary proof children, each strictly before the actual certified first VSS start',
   'hold on unexpected calendar, unknown carrier, unavailable current authority or missing required effect']}

def main():
 p=argparse.ArgumentParser(description=__doc__)
 p.add_argument('--runtime-context',type=Path,required=True);p.add_argument('--runtime-context-sha256',required=True)
 p.add_argument('--cohort-config',type=Path,required=True);p.add_argument('--before-blue',type=int,required=True)
 p.add_argument('--before-daa',type=int,required=True);p.add_argument('--out',type=Path,required=True)
 a=p.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin' and sys.version_info>=(3,11),'authorized Mac Python3.11+ required')
 need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==EV and not a.out.exists(),'new direct EV evidence directory required')
 sys.path.insert(0,str(EV))
 owner=module(OWNER,OWNER_SHA,'native_worker_runtime_owner');wire=module(WIRE,WIRE_SHA,'native_worker_wire')
 packets=module(PACKETS,PACKETS_SHA,'native_worker_packet_review')
 eligibility=module(ELIGIBILITY,ELIGIBILITY_SHA,'native_worker_future_eligibility')
 reader=module(READER,READER_SHA,'native_worker_source_reader')
 runtime={'path':str(a.runtime_context),'sha256':a.runtime_context_sha256};c=owner.current_context(runtime)
 config_ref=ref(checked(ref(a.cohort_config)));config=load(a.cohort_config)
 need(config['runtimeContext']==runtime,'worker config belongs to another runtime lineage')
 cohort_ref={'path':str(COHORT),'sha256':COHORT_SHA};checked(cohort_ref)
 cohort,ctx=owner.cohort_context(c,{'preparationHelper':cohort_ref,'context':config_ref})
 with ExitStack() as stack:
  for path in (owner.REPO/'target/.palw-native-validation.lock',owner.LIVE/'r13-operations/fleet.lock'):
   handle=stack.enter_context(path.open('r'));fcntl.flock(handle,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(owner.FLOOR);c['driver'].scan_operators(c['recovery'])
  before=owner.capture(c,require_synced=True);owner.preserve(c['protectedTrees'],before['protected'])
  native_sources=eligibility.validate_source(c['candidateValue'],wire)
  with ctx.peers() as peers:
   snap,rows=ctx.snapshot(peers,True);head=snap['fleet']['checkpoint'];cal=snap['calendar']
   need(head==before['checkpoint'] and type(cal['epoch']) is int and cal['epoch']>=5,'actual selected cohort5 or later required')
   proofs=[peer.call('getPalwStateProof',{'blockHash':head['block'],'collection':'kernel-aux-v32'}) for peer in peers]
   authenticated=authenticated_rows(proofs,head,reader)
   need(authenticated==rows and reader.decode_calendar(authenticated)==cal,'snapshot and verified public source differ')
   rows=authenticated;routes=cohort.holder_routes(ctx,rows,cal)
   stage=packets.stage_reservation(rows,cal['assignment'])
   contract=packets.source_contract(rows,cal);boundaries=packets.next_guard(cal,stage,head)
   certified=certified_successor_opening(rows,head,cal,contract,stage,packets,eligibility)
   crossing=boundary_scope(head,cal,contract,a.before_blue,a.before_daa,certified)
   holders=sorted(config['holders'],key=lambda r:r['node'])
   need([h['node'] for h in holders]==[1,2,3,4],'four exact native holder payers required')
   addresses=[h['feeAddress'] for h in holders];coins=[]
   for peer in peers:
    actual=peer.call('getUtxosByAddresses',{'addresses':addresses})['entries']
    coins.append(sorted(actual,key=lambda v:(v['address'],token(v['outpoint']))))
   need(all(v==coins[0] for v in coins),'four worker payer UTXO inventories differ')
   all_points=[];fees=[]
   for holder in holders:
    n=holder['node'];path=F/f'node-{n}/journal/common-fees-next.json';fee_ref=ref(path);fee=load(path)
    need(c['protectedTrees'][str(path.parent)].get(path.name)=={'bytes':path.stat().st_size,'sha256':fee_ref['sha256']},
         'fee plan not authenticated by current runtime context')
    need(set(fee)=={'genesis','maximum_fee_sompi','entries'} and fee['genesis']==head['genesis']
         and fee['maximum_fee_sompi']==700000,'native named-fee header differs')
    entries=[x for x in fee['entries'] if x['assignment']==cal['assignment']]
    names=cohort.packet_names(cal,routes[n]['seat'],n)
    need([r['packet'] for r in entries]==names and all(set(r)=={'assignment','packet','outpoint'} for r in entries),
         'installed fee slots differ from the actual61 selected duties')
    mine={token(v['outpoint']):v for v in coins[0] if v['address']==holder['feeAddress']}
    selected=[]
    for entry in entries:
     point=entry['outpoint'];txid,index=point.rsplit(':',1)
     wire.hexbytes(txid,64);need(index==str(int(index)) and 0<=int(index)<1<<32,'noncanonical named fee point')
     coin=mine.get(point)
     if coin:
      wire.utxo(coin['utxoEntry'])
      need(coin['utxoEntry']['scriptPublicKey']==holder['feeScriptPublicKey']
           and not coin['utxoEntry']['isCoinbase'],'worker coin owner/class differs')
     selected.append(dict(entry,node=n,maximumFeeSompi=700000,sourceCoin=coin))
     all_points.append(point)
    need(holder['journal']==str(F/f'node-{n}/journal'),'worker journal path differs from actual native node')
    fees.append({'node':n,'plan':fee_ref,'payerAddress':holder['feeAddress'],'payerScriptPublicKey':holder['feeScriptPublicKey'],
                 'journal':holder['journal'],'entries':selected})
   need(len(all_points)==len(set(all_points))==61,'exact61 nonoverlapping native fee duties required')
   need(all(peer.call('getBlockDagInfo')['sink']==head['block'] for peer in peers),'selected source changed during worker scope')
  after=owner.capture(c,require_synced=True)
  need(after['checkpoint']==head and after['processes']==before['processes'] and after['clock']==before['clock'],
       'source/process/clock changed during worker scope')
  owner.preserve(before['protected'],after['protected'])
  a.out.mkdir(mode=0o700)
  proof_refs=[save(a.out/f'native-source-proof-node-{n}.json',proof) for n,proof in enumerate(proofs,1)]
  committed={'point':head['parent'],'root':head['palwCommitment'],'committedBy':head['block']}
  for path,digest in ((READER,READER_SHA),(COHORT,COHORT_SHA),(PACKETS,PACKETS_SHA),(ELIGIBILITY,ELIGIBILITY_SHA),(PRODUCER,PRODUCER_SHA)):
   checked({'path':str(path),'sha256':digest})
  evidence=save(a.out/'native-source.json',{'before':before,'after':after,'nativeSnapshot':snap,
       'nativeCalendarSourceProofs':proof_refs,'committedState':committed,
       'proofReader':{'path':str(READER),'sha256':READER_SHA},'allFourNativePreimagesAndCanonicalAuxRootsVerified':True,
       'allFourRowsEqual':True,'allFourPublicCoinsEqual':True,'publicCoinsByNode':coins})
  helpers=[cohort_ref,{'path':str(READER),'sha256':READER_SHA},{'path':str(PRODUCER),'sha256':PRODUCER_SHA}]
  value={'schema':'same-claim-native-worker-future-scope-v1','status':'PREPARED_NOT_ADVANCED','helper':ref(Path(__file__).resolve()),
   'runtimeHelper':{'path':str(OWNER),'sha256':OWNER_SHA},'runtimeContext':runtime,'candidate':c['candidate'],
   'cohortConfig':config_ref,'preparationHelper':cohort_ref,'dependencies':helpers,'nativeSources':native_sources,
   'packetParser':{'path':str(PACKETS),'sha256':PACKETS_SHA},
   'producerPolicy':{'path':str(PRODUCER),'sha256':PRODUCER_SHA},
   'packetEligibility':{'path':str(ELIGIBILITY),'sha256':ELIGIBILITY_SHA},'source':head,'calendar':cal,'holderRoutes':routes,
   'nativeContract':contract,'nativeBoundaries':boundaries,'successorBoundary':crossing,'committedState':committed,
   'stageReservation':stage,'fees':fees,'beforeBlue':a.before_blue,'beforeDaa':a.before_daa,
   'maximumWorkerTransactions':61,'maximumFeePerWorkerSompi':700000,'maximumAll61FeeSompi':42700000,
   'allowedPurposeOrdinals':[0,1,2],'allowedLocalPaidPackets':False,'actualRoleBoundaryBlue':cal['rounds'][2]['blue'][0],
   'sourceEvidence':evidence,'sourceProofs':proof_refs,'sourceProof':proof_refs[0],'pendingOrdinaryMayBePresent':True,
   'privateKeyReads':0,'signatures':0,'submissions':0,'runtimeOperations':0}
  output=save(a.out/'worker-scope.json',value)
  print(json.dumps({'workerScope':output,'source':head,'runtimeOperations':0}),flush=True)
if __name__=='__main__':main()
