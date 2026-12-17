#!/opt/homebrew/bin/python3
"""Public boundary checks for one existing-P2 native GC2 worker installation.

This module neither signs nor submits, launches, stops, or mines. It checks an
actual funded job, admitted Panel openings, retained public custody metadata,
and the exact append to native fee routing. Native consensus retains admission
and payment authority. No MinimalGC2 or alternate stage path is introduced.
"""
from __future__ import annotations
import copy, hashlib, importlib.util, json, os, re, stat
from contextlib import closing
from pathlib import Path

EV=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F=EV.parent/'mac-devnet-short-court-rolling-three'
GC2=EV/'native_gc2_worker_packets_v1.py';GC2_SHA='f8a89a71574140d29c269c32cebf31dfb320e694a49a9a5b0951843e6203008a'
WIRE=EV/'native_worker_wire.py';WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
READER=EV/'same_claim_orchestrator.py';READER_SHA='b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8'
COHORT=EV/'same_claim_cohorts.py';COHORT_SHA='3321ecb02222e04fba01e69d17ff8b9d29da918c12ee18721e7d78bad856f333'
PRODUCER_PREFLIGHT=F/'evidence/mac-devnet-short-court-rolling-three-source-producer-preflight.json'
PRODUCER_PREFLIGHT_SHA='e48bf3c762b70d3a6a398d9092d28b5974b8acafc7fd47c9430772257a184f3a'
SOURCES={
 'consensus/core/src/palw_gc2/panel_v2.rs':'6acef7fc3477a477e0ea1a22a9c4b219645462841b8384cd394c79fa6dcab4d5',
 'consensus/core/src/palw_gc2/panel.rs':'11b133b7be0184f435f1aa2fc0c41fd8fda45884cf584008dbd1f2e8cd437f7d',
 'consensus/core/src/palw_state_v2/gc2_panel_v2.rs':'b098e048566b5dcd818ae0f173cd50f9ea3f65600668efc22d93d0b292bb516d',
 'consensus/core/src/palw_state_v2/gc2_panel_v2/rows.rs':'123e87d06f19bf64e7ecf67f56c5e664258e528b2eac909b09acd907279e1a9f',
 'kaspad/src/palw_tb1_holder/worker_authority.rs':'f81035ca04ed15216f738158ef41cd0800cca4fd01defcc4c6c173a08003ee89',
 'kaspad/src/palw_tb1_holder/gc2_panel_gateway.rs':'352a10ef35ab21b12b1e70bbf11c6f4144ace3d7b584c6682ad6a3956194c02d',
 'kaspad/src/palw_tb1_holder/successor_exchange/funding.rs':'249c8d3dc97594d39dbd52adbb544e894c77a327a02044c0d14a8b5a96e7ee57',
 'misaka/apps/cli/src/paid_submission/gc2_deal.rs':'9d02a997d381a7ea69adc4f418b6615ff2ea274a60d518d192cb9d03297bfa27',
 'misaka/apps/cli/src/paid_submission.rs':'5f507daa19facc62cae4f43182644cbf0e00e434ec233d73bee2873af8562941',
 'misaka/palw/remote/src/tb1_exposure/common_keys.rs':'59940589c51d411920b2a7f2f836687313d224c4e2d7d3e98c70265d7873e740',
 'misaka/palw/remote/src/tb1_exposure/gc2_panel_vote.rs':'9bf98eab651f1f571630ac04f72382ca9fc8181d2cdaff8e8e77a6212a0beeda',
 'rpc/core/src/convert/utxo.rs':'f356a0ff6d9e1b3528d6bdf8e466720177e272f003928cfb0bc1de57aea48c31'}

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def load(p):return json.loads(Path(p).read_bytes())
def checked(v):
 need(set(v)=={'path','sha256'},'exact public file reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p
      and re.fullmatch('[0-9a-f]{64}',v['sha256']) and sha(p)==v['sha256'],'changed/noncanonical public reference')
 return p
def module(p,digest,name):
 checked({'path':str(p),'sha256':digest});s=importlib.util.spec_from_file_location(name,p)
 m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def modules():return module(GC2,GC2_SHA,'gc2_install_packets'),module(WIRE,WIRE_SHA,'gc2_install_wire'),module(READER,READER_SHA,'gc2_install_reader')
def token(p):return p['transactionId']+':'+str(p['index'])
def row_meta(p):return {'bytes':Path(p).stat().st_size,'sha256':sha(p)}
def public_snapshot(p):
 p=checked(ref(p));need(p.stat().st_size<=1048576,'bounded public runtime configuration required')
 return {'file':ref(p),'rawHex':p.read_bytes().hex()}
def snapshot_value(value,before):
 raw=bytes.fromhex(value['rawHex']);need(len(raw)<=1048576 and hashlib.sha256(raw).hexdigest()==value['file']['sha256'],
      'retained public configuration bytes differ')
 p=Path(value['file']['path']);need(before['protected'][str(p.parent)].get(p.name)=={'bytes':len(raw),'sha256':value['file']['sha256']},
      'retained configuration is not the exact before-image')
 return json.loads(raw)
def validate_source(candidate,g,w):
 manifest=load(checked(candidate['manifest']))
 need(all(manifest.get(k)==v for k,v in SOURCES.items()),'native GC2 installation owners differ from decoder source')
 return {'gc2':g.validate_source(candidate,w),'runtimeFiles':SOURCES,'candidateManifest':candidate['manifest']}

def authenticated_rows(proofs,head,reader):
 need(len(proofs)==4 and head['parentStateRoot']==head['palwCommitment'],'four actual native parent-state proofs required')
 class Peer:
  def __init__(self,p):self.p=p
  def call(self,method,args):
   need(method=='getPalwStateProof' and args=={'blockHash':head['block'],'collection':'kernel-aux-v32'},'unexpected proof request')
   return self.p
 values=[]
 for p in proofs:
  need(p['available'] and p['blockHash']==head['block'] and p['collection']=='kernel-aux-v32'
       and p['header']['hash']==head['block'] and p['header']['palwStateRoot']==head['palwCommitment'],'native public proof header differs')
  values.append(reader.read_rows(Peer(p),head))
 need(all(p==proofs[0] for p in proofs) and all(v==values[0] for v in values),'four authenticated native states differ')
 return values[0]

def enrollment(rows,profile,registration,slot,panel_id,worker_key,model,head,g):
 """Decode an already admitted native opening; no local signature authority."""
 scope=hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-scope/v2'+g.hx(profile)+g.hx(registration)+slot.to_bytes(8,'little')).digest()
 key=b'gc2/panel-enrollment/v2/'+scope+g.hx(panel_id);raw=g.required(rows,key,limit=1<<20);r=g.Reader(raw)
 origin={'version':r.u(2),'selectedParent':r.hash(),'parentInnerRoot':r.hash(),'accepted':r.context(),
         'source':r.hash(),'index':r.u(4),'transaction':r.hash(),'packetCommitment':r.hash(),
         'feeInputsCommitment':r.hash(),'actualFee':r.u(8),'matureDaa':r.u(8)}
 need(r.pos==494 and origin['version']==2 and origin['actualFee']>0 and origin['index']>0
      and origin['matureDaa']<=origin['accepted']['daa']<=head['daa'],'native Panel acceptance origin differs')
 size=r.u(4);packet=r.take(size);r.finish();need(packet[:8]==b'MSKGC2P2','native Panel packet tag differs')
 need(hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-packet/v2'+size.to_bytes(4,'little')+packet).hexdigest()
      ==origin['packetCommitment'],'native Panel packet commitment differs')
 t=g.Reader(packet[8:]);terms={'version':t.u(2),'profile':t.hash(),'registration':t.hash(),'slot':t.u(8),
    'model':t.hash(),'bond':t.point(),'workerKey':t.take(2592).hex(),'roleGeneration':t.u(8),
    'gateCapital':t.u(8),'g14Liability':t.u(8),'notBefore':t.u(8),'until':t.u(8),'retentionUntil':t.u(8),
    'resourceEnvelope':t.hash(),'positions':t.u(2)}
 need(t.pos==2976 and terms['version']==2 and terms['roleGeneration']==1
      and terms['profile']==profile and terms['registration']==registration and terms['slot']==slot
      and terms['model']==model and terms['workerKey']==worker_key
      and 0<terms['positions'] and terms['gateCapital']>0 and terms['g14Liability']>0
      and terms['notBefore']<=head['daa']<terms['until']<=terms['retentionUntil']<(1<<64)-1,
      'native Panel opening changes exact job, retained worker, model or original finite duty')
 need(hashlib.sha3_512(b'MISAKA/PALW/GC2/common-panel-id/v2'+packet[8:8+2976]).hexdigest()==panel_id,
      'native Panel enrollment identity differs')
 n=t.u(4);need(0<n<=1<<20,'bounded retained registration context required');context=t.take(n)
 n=t.u(4);need(0<n<=65536,'bounded registered descriptor required');descriptor=t.take(n)
 signatures=t.take(3*4627);t.finish();need(len(signatures)==13881,'three retained original Panel signatures required')
 return {'enrollment':panel_id,'scope':scope.hex(),'origin':origin,'terms':terms,'row':g.refrow(key,raw),
         'packetSha256':hashlib.sha256(packet).hexdigest(),'contextSha256':hashlib.sha256(context).hexdigest(),
         'descriptorSha256':hashlib.sha256(descriptor).hexdigest(),'nativeAdmissionRequired':True}

def validate_fee_append(old,new,base,slot,c1,g):
 need(re.fullmatch('[0-9a-f]{128}:(0|[1-9][0-9]*)',c1) is not None and int(c1.split(':')[1])<(1<<32),
      'C1 requires one explicit ordinary native outpoint')
 need(isinstance(old,dict) and set(old)==set(new)==set(base)=={'genesis','maximum_fee_sompi','entries'},'native fee routing schema differs')
 header=lambda v:{k:v[k] for k in ('genesis','maximum_fee_sompi')}
 need(header(old)==header(new)==header(base) and new['maximum_fee_sompi']==700000,'native fee header/cap changes')
 need(isinstance(old['entries'],list) and old['entries'][:len(base['entries'])]==base['entries'],'retained native/TB1 fee prefix changed')
 names=g.packet_names();extension=[{'assignment':slot,'packet':n,'outpoint':'gc2-reservation'} for n in names]
 extension.append({'assignment':slot,'packet':'gc2-panel-c1.packet','outpoint':c1})
 need(not any(v['assignment']==slot for v in old['entries']),'slot already installed; reuse its typed runtime receipt')
 need(not any(v['outpoint']==c1 for v in old['entries']),'C1 point already belongs to another native duty')
 need(new['entries']==old['entries']+extension,'must retain every old fee entry and append exactly165+C1')
 need(len(names)==165 and len({(v['assignment'],v['packet']) for v in new['entries']})==len(new['entries']),
      'native duty aliases are repeated')
 return {'previousEntries':len(old['entries']),'retainedBaseEntries':len(base['entries']),
         'appendedReservationRoutes':165,'appendedC1Routes':1,'ordinaryC1Outpoint':c1,'maximumFeeSompi':700000}

def custody(path,node,before):
 """Only metadata and the already captured protected hash; never read a seed."""
 p=Path(path);need(p.is_absolute() and p.parent==F/f'node-{node}/keys' and p.is_file()
      and not p.is_symlink() and p.resolve(strict=True)==p,'retained native custody path differs')
 meta=before['protected'].get(str(p.parent),{}).get(p.name)
 need(meta is not None and meta['bytes']==p.stat().st_size and meta['bytes'] in (32,64,65,66)
      and re.fullmatch('[0-9a-f]{64}',meta['sha256'])
      and stat.S_IMODE(p.stat().st_mode)==0o600,'retained native custody metadata/mode differs')
 return {'path':str(p),'protected':meta,'mode':'0600','privateContentsReadByInstallValidator':False}

def artifact_binding(c,cfg,before):
 source={'path':str(PRODUCER_PREFLIGHT),'sha256':PRODUCER_PREFLIGHT_SHA};producer=load(checked(source))
 paths=[v.split('=',1)[1] for v in producer['argv'] if v.startswith('--palw-class-artifact=')]
 models=[v.split('=',1)[1] for v in producer['argv'] if v.startswith('--palw-producer-class=')]
 need(paths==[cfg['artifact']] and models==[cfg['modelClassId']],
      'Panel model/asset must match the original approved source producer binding')
 artifact=Path(cfg['artifact']);meta=before['protected'].get(str(artifact.parent),{}).get(artifact.name)
 expected=c['protectedInputs'].get(str(artifact)) or (meta or {}).get('sha256')
 need(expected is not None and sha(artifact)==expected,'admitted model artifact lost its retained runtime binding')
 return {'file':{'path':str(artifact),'sha256':expected},'approvedSourceProducer':source,'modelClassId':cfg['modelClassId']}

def signed_admission(path,kind,contract,genesis,g,w):
 value=load(checked(ref(path)))
 need(set(value)=={'genesis','pinned_block','source_parent','transactions'} and value['genesis']==genesis
      and len(value['transactions'])==1,'exact retained native paid admission required')
 tx=g.canonical_tx(value['transactions'][0],w);auth=contract[kind]
 need(tx['id']==auth['transaction'] and tx['subnetworkId']==w.LIFECYCLE
      and len(tx['inputs'])==len(tx['outputs'])==1,'native paid admission does not bind actual authorization')
 g.hx(value['pinned_block']);g.hx(value['source_parent'])
 return {'record':ref(path),'transaction':tx,'authorization':auth,'sourceParent':value['pinned_block']}

def funding_status(status,contract,head,candidate_daa):
 need(status['statusViewVersion']==status['version']==6 and status['point']==head['block']
      and status['stateDaa']==head['daa'] and status['stateBlue']==head['blue']
      and status['candidateBlue']==head['blue']+1 and status['candidateDaa']==candidate_daa
      and status['reservation']==contract['reservation'] and status['slot']==contract['slot']
      and status['profile']==contract['protocolProfile'] and status['acceptedPlan']==contract['plan']['transaction']
      and status['planAcceptedAt']==contract['plan']['acceptedBlock'] and status['authorityAnchor']==contract['authorityAnchor']
      and status['holderKeyHashes']==contract['holderKeyHashes'] and status['funded'] is True,
      'GC2 native funded view changes actual original authority or candidate clock')
 need(len(status['stages'])==7 and all(all(actual[k]==original[k] for k in
      ('stage','unitQuota','sourceDaa','deadlineDaa','minimumPredecessorEdges'))
      for original,actual in zip(contract['booking']['stages'],status['stages'],strict=True)),
      'GC2 native view changes original signed service windows/quotas')

def opening_binding(d,job,bounds,reader):
 path=d/'p2-signed-opening.json';opened=load(path)
 need(reader.public_opening_bounds(opened)==bounds and opened['review']['source']['header']==job['opening']['block']
      and opened['review']['source']['slot']==job['slot'] and bounds['deadline']==job['expiry']
      and bounds['quoteUntil']==job['quoteEnd'],'GC2 actual signed owner opening/job/bounds differ')
 return ref(path)

def original_fee_inventory(contract,inventory,script,c1):
 need(isinstance(inventory,list) and len(inventory)<=4096,'bounded original sponsor inventory required')
 by_point={token(v['outpoint']):v for v in inventory};need(len(by_point)==len(inventory),'duplicate original sponsor coin rows')
 points=[token(p) for p in contract['originalFeeInputs']]
 need(len(points)==len(set(points)) and c1 not in points and all(p in by_point for p in points),
      'original native service fee inputs are absent, repeated, or also assigned to C1')
 coins=[by_point[p] for p in points]
 need(all(v['utxoEntry']['scriptPublicKey']==script and v['utxoEntry']['isCoinbase'] is False
      and type(v['utxoEntry']['amount']) is int and v['utxoEntry']['amount']>0 for v in coins),
      'original service fees are not ordinary retained sponsor coins')
 total=sum(v['utxoEntry']['amount'] for v in coins);maximum=sum(v['units'] for v in contract['policy']['stages'])*min(700000,contract['policy']['feesPerServiceUnit'])
 need(maximum<total<(1<<64),'actual original service fee inputs must cover the finite signed ceiling and positive change')
 return {'coins':coins,'totalSompi':total,'maximumFeeSompi':maximum,'minimumRetainedChangeSompi':total-maximum}

def canonical_inventory(inventory):
 """RPC index conversion iterates HashMaps; ordering is not state authority."""
 need(isinstance(inventory,list) and len(inventory)<=4096,'bounded native sponsor inventory required')
 for v in inventory:
  point=v['outpoint'];need(re.fullmatch('[0-9a-f]{128}',point['transactionId']) is not None
       and type(point['index']) is int and 0<=point['index']<(1<<32) and isinstance(v['address'],str),
       'noncanonical public sponsor outpoint/address')
 need(len({token(v['outpoint']) for v in inventory})==len(inventory),'native sponsor inventory repeats an outpoint')
 return sorted(inventory,key=lambda v:(v['outpoint']['transactionId'],v['outpoint']['index'],v['address']))

def staged(c,p,before,rows,cal,g,w):
 stage_path=checked(p['gc2Stage']);job_path=checked(p['job']);config_path=checked(p['seriesConfig'])
 need(job_path.is_relative_to(EV) and job_path.name=='job.json' and stage_path==job_path.parent/'worker-stage/install-review.json',
      'exact actual attempt worker stage required')
 d=job_path.parent;stage=load(stage_path);job=load(job_path);cfg=load(config_path);head=before['checkpoint']
 need(cfg['runtimeContext']==c['contextRef'] and cfg['cli']==c['cliBinary'] and cfg['genesis']==head['genesis']
      and cfg['capacity']==c.get('installedCapacity') and job['capacity']==cfg['capacity'],
      'actual series configuration changed runtime, native binary, genesis or installed capacity')
 need(type(job['attempt']) is int and 1<=job['attempt']<=cfg['maximumAttempts']<=16
      and Path(cfg['run'])==d.parent and d.name==f"attempt-{job['attempt']:02d}",
      'actual job is outside the finite normal series')
 need(stage['source']==head and stage['assignment']==job['assignment']==cal['assignment']
      and job['genesis']==head['genesis'] and job['calendar']==cal
      and stage['namedPackets']==165 and stage['reservedServiceUnits']==101
      and stage['runtimeFilesChanged']==0 and stage['requiresControlledRestart'] is True,
      'staged native assignment/source or finite service authority differs')
 bounds_path=d/'opening-bounds.json';bounds=load(bounds_path)
 reader=module(READER,READER_SHA,'gc2_install_owner_opening');opening=opening_binding(d,job,bounds,reader)
 funding=stage['selectedFunding'];contract=g.source_contract(rows,funding['reservation'])
 need(funding['point']==head['block'] and funding['funded'] is True and funding['slot']==stage['slot']==bounds['slot']==contract['slot']
      and contract['round']['genesis']==head['genesis'] and contract['protocolProfile']==cfg['p2ProfileId'],
      'selected PLAN6/DEAL2 contract differs from actual staged job')
 need(sum(v['units'] for v in contract['policy']['stages'])==101 and head['blue']<p['beforeBlue']<=contract['exchangeFromBlue']
      and head['daa']<p['beforeDaa']<=min(contract['round']['releaseFromDaa'],contract['round']['deadlineExclusiveDaa'],job['expiry']),
      'GC2 install must finish before original exchange/release/expiry bounds')
 funding_status(funding,contract,head,before['nodes'][0]['virtualDaa'])
 checked(job['fundingReceipt']);checked(job['temporalAdmission']);checked(job['capacity'])
 actual_funds=load(checked(job['fundingReceipt']));ordinary=load(d/'ordinaryC1-funding.json')
 coin=actual_funds['gc2']['ordinaryC1']['coin'];sponsor=cfg['sponsor']
 need(sponsor['node']==2 and ordinary['fee_cap']==700000 and ordinary['point']==coin['outpoint']
      and ordinary['payer_seed']==sponsor['keyPath'],'C1 changes actual fee input or retained sponsor')
 sponsor_key=g.hx(sponsor['publicKeyHex'],2592)
 script='000076c440'+hashlib.blake2b(sponsor_key,digest_size=64,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'
 need(script=='000076c440'+contract['booking']['sponsor']+'88a6' and coin['utxoEntry']['scriptPublicKey']==script
      and coin['utxoEntry']['isCoinbase'] is False and coin['utxoEntry']['amount']>700000,'C1 actual ordinary sponsor coin differs')
 sponsor_custody=custody(sponsor['keyPath'],2,before)
 actual_panels=cfg['panels'];need(len(actual_panels)==3 and len({v['workerNode'] for v in actual_panels})==3,'three distinct Panel worker nodes required')
 expected_workers=[];panel_proofs=[];custodies=[];files=[];targets=set()
 records=[p['gc2Stage'],p['job'],p['seriesConfig'],ref(bounds_path),opening,ref(d/'ordinaryC1-funding.json'),job['fundingReceipt'],job['temporalAdmission']]
 for i,panel in enumerate(actual_panels,1):
  node=panel['workerNode'];need(type(node) is int and 1<=node<=4,'invalid Panel worker node')
  public=g.hx(panel['workerPublicKeyHex'],2592);actor=hashlib.sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+public).hexdigest()
  native_path=d/f'panel-{i}/native-review.json';native=load(native_path);eid=native['enrollment']['enrollment']
  need(native['workerActor']==actor,'actual native enrollment worker differs')
  proof=enrollment(rows,cfg['p2ProfileId'],bounds['registration'],job['slot'],eid,panel['workerPublicKeyHex'],cfg['modelClassId'],head,g)
  target=F/f'node-{node}/journal/gc2-panel-worker.json'
  item=next((v for v in stage['files'] if v['target']==str(target)),None);need(item is not None,'missing staged Panel settings')
  proposed=checked(item['proposed']);value=load(proposed)
  need(value=={'version':2,'genesis':head['genesis'],'profile':cfg['p2ProfileId'],'workerActor':actor,
              'workerSeed':panel['workerKeyPath'],'model':cfg['artifact']},'Panel settings change actor, custody or admitted model')
  # These settings are re-used across attempts. A different actor/model needs a
  # separate custody/retirement transition; this installer cannot reassign it.
  if item['previous'] is not None:need(load(checked(item['previous']))==value,'GC2 install cannot replace another Panel principal/model')
  custodies.append(custody(panel['workerKeyPath'],node,before));panel_proofs.append(proof)
  expected_workers.append({'node':node,'actor':actor,'enrollment':eid});records.append(ref(native_path))
  targets.add(str(target))
 need(stage['workers']==expected_workers and len({v['actor'] for v in expected_workers})==3,'three staged worker/enrollment identities differ')
 artifact=artifact_binding(c,cfg,before)
 fee_path=F/'node-2/journal/common-fees-next.json';targets.add(str(fee_path))
 cohort=module(COHORT,COHORT_SHA,'gc2_install_current_tb1_routes');routes=cohort.holder_routes(None,rows,cal);tb1=[]
 for node in range(1,5):
  path=F/f'node-{node}/journal/common-fees-next.json';value=load(path)
  need(before['protected'][str(path.parent)].get(path.name)==row_meta(path),'current TB1 fee file lost its protected binding')
  entries=[v for v in value['entries'] if v['assignment']==cal['assignment']]
  need([v['packet'] for v in entries]==cohort.packet_names(cal,routes[node]['seat'],node)
       and all(v['outpoint']!='gc2-reservation' for v in entries),'original61 physical TB1 duties are not installed')
  tb1.append({'node':node,'configuration':public_snapshot(path),'entries':entries,'route':routes[node],
              'peers':public_snapshot(path.parent/'successor-peers.json')})
 need(sum(len(v['entries']) for v in tb1)==61,'exact original61 TB1 payment routes required')
 need(len(stage['files'])==4 and {v['target'] for v in stage['files']}==targets,'only three Panel settings and sponsor fee file may be installed')
 fee_row=next(v for v in stage['files'] if v['target']==str(fee_path));need(fee_row['previous'] is not None,'existing native fee prefix required')
 prefix=validate_fee_append(load(checked(fee_row['previous'])),load(checked(fee_row['proposed'])),load(fee_path.parent/'common-fees.json'),contract['slot'],token(coin['outpoint']),g)
 for item in stage['files']:
  target=Path(item['target']);proposed=checked(item['proposed']);old=item['previous']
  need(proposed.is_relative_to(d/'worker-stage') and proposed.stat().st_size<=1048576 and target.parent.resolve(strict=True)==target.parent
       and str(target.parent) in before['protected'],'staged runtime target or extent differs')
  previous=before['protected'][str(target.parent)].get(target.name)
  if old is None:need(previous is None and not target.exists() and not target.is_symlink(),'new Panel destination already exists')
  else:need(checked(old)==target and previous==row_meta(target),'staged previous file differs from protected native runtime')
  files.append({'target':str(target),'proposed':item['proposed'],'previous':old,'previousMeta':previous,
     'proposedMeta':row_meta(proposed),'mode':stat.S_IMODE(target.stat().st_mode) if old else 0o600,
     'kind':'fees' if target==fee_path else 'panel'})
  need(files[-1]['mode']&0o022==0,'runtime target is group/world writable')
 admissions=[signed_admission(d/'plan-paid.json','plan',contract,head['genesis'],g,w),
             signed_admission(d/'deal-paid.json','funding',contract,head['genesis'],g,w)]
 records.extend(v['record'] for v in admissions)
 cap=min(700000,contract['policy']['feesPerServiceUnit'])
 need(0<cap<=700000,'finite native GC2 service fee cap required')
 return {'schema':'same-claim-native-gc2-install-inputs-v1','source':head,'calendar':cal,'contract':contract,
   'stage':stage,'stageReference':p['gc2Stage'],'job':p['job'],'seriesConfig':p['seriesConfig'],'records':records,
   'files':sorted(files,key=lambda v:v['target']),'panels':panel_proofs,'custody':custodies,'sponsorCustody':sponsor_custody,
   'artifact':artifact,'ordinaryC1Coin':coin,'sponsorScript':script,'feeAppend':prefix,
   'admissions':admissions,'maximumNativePayments':101,'maximumFeePerPaymentSompi':cap,'maximumAllNativeFeeSompi':101*cap,
   'tb1Prefix':tb1,'c1PacingIncluded':False,'workerPrivateContentsRead':False,'noAuthorityBeyondOriginalContracts':True}

def collect(c,p,before,owner):
 """All RPCs are reads, held under the caller's original two exclusive locks."""
 g,w,reader=modules();sources=validate_source(c['candidateValue'],g,w);head=before['checkpoint'];proofs=[];status=[];coins=[];raw_coins=[];histories=[]
 views=[]
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   request=lambda method,args=None:c['audit'].request(peer,method,args) if args is not None else c['audit'].request(peer,method)
   dag=request('getBlockDagInfo');need(dag['sink']==head['block'],'GC2 installation source moved')
   proofs.append(request('getPalwStateProof',{'blockHash':head['block'],'collection':'kernel-aux-v32'}))
   views.append({'daa':dag['virtualDaaScore']})
   need(request('getBlockDagInfo')==dag,'GC2 source drift during proof collection')
 rows=authenticated_rows(proofs,head,reader);cal=reader.decode_calendar(rows)
 inputs=staged(c,p,before,rows,cal,g,w);contract=inputs['contract']
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   request=lambda method,args=None:c['audit'].request(peer,method,args) if args is not None else c['audit'].request(peer,method)
   dag=request('getBlockDagInfo');need(dag['sink']==head['block'] and dag['virtualDaaScore']==views[n-1]['daa'],'GC2 native clock moved')
   q=request('getPalwFenceSchedule',{'view':'gc2-conditional-status-v6','key':f"{head['block']}/{contract['reservation']}/{head['blue']+1}/{dag['virtualDaaScore']}"})
   need(q['available'] and q['found'] and q['nowDaa']==head['daa'],'actual native conditional funding view unavailable');v=json.loads(q['viewJson'])
   need(v==inputs['stage']['selectedFunding'],'current selected conditional funding differs from stage')
   status.append(q);inventory=request('getUtxosByAddresses',{'addresses':[inputs['ordinaryC1Coin']['address']]})['entries']
   need(inputs['ordinaryC1Coin'] in inventory,'C1 original sponsor input is no longer unspent')
   raw_coins.append(inventory);coins.append(canonical_inventory(inventory))
   reports=[]
   # Admission locators are checked in the actual selected history; stored
   # packet JSON or a native view alone is not an ordinary acceptance proof.
   for adm in inputs['admissions']:
    accepted=adm['authorization']['acceptedBlock'];txid=adm['transaction']['id']
    chain=request('getVirtualChainFromBlock',{'startHash':adm['sourceParent'],'includeAcceptedTransactionIds':True})
    matches=[v['acceptingBlockHash'] for v in chain['acceptedTransactionIds'] if txid in v['acceptedTransactionIds']]
    need(not chain['removedChainBlockHashes'] and matches==[accepted],'PLAN6/DEAL2 was not ordinarily accepted exactly once')
    accepted_block=request('getBlock',{'hash':accepted,'includeTransactions':False})['block']
    need(accepted_block['verboseData']['isChainBlock'] and accepted_block['header']['daaScore']==adm['authorization']['acceptedDaa'],
         'native admission acceptance header differs')
    source=request('getBlock',{'hash':accepted_block['verboseData']['selectedParentHash'],'includeTransactions':True})['block']
    txs=[g.canonical_tx(t,w) for t in source['transactions'] if t['subnetworkId']==w.LIFECYCLE]
    txs=[t for t in txs if t['id']==txid]
    need(source['verboseData']['isChainBlock'] and source['verboseData']['selectedParentHash']==adm['sourceParent']
         and len(txs)==1 and w.encode(txs[0])==w.encode(adm['transaction']),'retained PLAN6/DEAL2 bytes differ from actual native source body')
    reports.append({'transaction':txid,'history':chain,'accepted':accepted_block,'source':source})
   for panel in inputs['panels']:
    origin=panel['origin'];accepted=request('getBlock',{'hash':origin['accepted']['block'],'includeTransactions':False})['block']
    source=request('getBlock',{'hash':origin['source'],'includeTransactions':True})['block']
    need(accepted['verboseData']['isChainBlock'] and source['verboseData']['isChainBlock']
         and accepted['verboseData']['selectedParentHash']==origin['selectedParent']
         and accepted['header']['blueScore']==origin['accepted']['blue'] and accepted['header']['daaScore']==origin['accepted']['daa'],
         'native Panel selected ancestry/acceptance context differs')
    tx=g.canonical_tx(source['transactions'][origin['index']],w)
    need(tx['id']==origin['transaction'] and hashlib.sha256(bytes.fromhex(tx['payload'])).hexdigest()==panel['packetSha256'],
         'native admitted Panel locator changes exact original signed payload')
    chain=request('getVirtualChainFromBlock',{'startHash':origin['selectedParent'],'includeAcceptedTransactionIds':True})
    matches=[v['acceptingBlockHash'] for v in chain['acceptedTransactionIds'] if tx['id'] in v['acceptedTransactionIds']]
    need(not chain['removedChainBlockHashes'] and matches==[origin['accepted']['block']],'Panel fee lacks unique ordinary acceptance')
    reports.append({'enrollment':panel['enrollment'],'history':chain,'accepted':accepted,'source':source})
   histories.append(reports);need(request('getBlockDagInfo')==dag,'GC2 source moved during actual acceptance proof')
 need(all(v==status[0] for v in status) and all(v==coins[0] for v in coins) and all(v==histories[0] for v in histories),
      'four native funding/coin/acceptance histories disagree')
 original_fees=original_fee_inventory(contract,coins[0],inputs['sponsorScript'],token(inputs['ordinaryC1Coin']['outpoint']))
 return dict(inputs,sourceProofs=proofs,nativeStatus=status,ordinaryC1Inventories=coins,rawOrdinaryC1Inventories=raw_coins,
             originalServiceFunding=original_fees,
             actualAdmissionHistory=histories,nativeSources=sources)

def file_classification(files,actual):
 """Exact before/proposed states only; anything else requires a separate review."""
 result=[]
 for r in files:
  got=actual.get(r['target']);before=r['previousMeta'];after=r['proposedMeta']
  need(got in (before,after),'GC2 target has unknown bytes; no retry or rollback allowed')
  result.append({'target':r['target'],'state':'installed' if got==after else 'pending','before':before,'after':after})
 return result

def validate_recorded(c,p,before,inputs,g,w,reader):
 """Recheck immutable installation evidence without reading past live filenames.

 Historical fee-before images are retained as public bytes in the review and as
 atomic-install archives. Old live paths can legitimately hold later appends.
 """
 need(inputs['schema']=='same-claim-native-gc2-install-inputs-v1' and inputs['source']==before['checkpoint']
      and inputs['nativeSources']==validate_source(c['candidateValue'],g,w),'GC2 recorded source/decoder binding differs')
 rows=authenticated_rows(inputs['sourceProofs'],inputs['source'],reader);cal=reader.decode_calendar(rows)
 need(cal==inputs['calendar'],'GC2 recorded native calendar differs')
 stage=load(checked(p['gc2Stage']));job=load(checked(p['job']));cfg=load(checked(p['seriesConfig']))
 need(stage==inputs['stage'] and inputs['stageReference']==p['gc2Stage'] and inputs['job']==p['job']
      and inputs['seriesConfig']==p['seriesConfig'] and cfg['runtimeContext']==c['contextRef'],
      'GC2 actual retained stage/job/config binding differs')
 for item in inputs['records']:checked(item)
 contract=g.source_contract(rows,stage['selectedFunding']['reservation']);need(contract==inputs['contract'],'GC2 original native contract changed')
 head=before['checkpoint'];d=Path(p['job']['path']).parent;bounds=load(d/'opening-bounds.json')
 opening_binding(d,job,bounds,reader);funding_status(stage['selectedFunding'],contract,head,before['nodes'][0]['virtualDaa'])
 need(stage['source']==head and stage['assignment']==job['assignment']==cal['assignment'] and job['calendar']==cal
      and job['genesis']==cfg['genesis']==head['genesis'] and cfg['p2ProfileId']==contract['protocolProfile']
      and cfg['cli']==c['cliBinary'] and cfg['capacity']==job['capacity']==c.get('installedCapacity')
      and stage['slot']==bounds['slot']==contract['slot'] and stage['namedPackets']==165
      and stage['reservedServiceUnits']==sum(v['units'] for v in contract['policy']['stages'])==101
      and stage['runtimeFilesChanged']==0 and stage['requiresControlledRestart'] is True,
      'recorded GC2 source, native authority, runtime or route budget differs')
 need(Path(cfg['run'])==d.parent and type(job['attempt']) is int and 1<=job['attempt']<=cfg['maximumAttempts']<=16
      and d.name==f"attempt-{job['attempt']:02d}",'recorded job leaves finite actual attempt series')
 need(head['blue']<p['beforeBlue']<=contract['exchangeFromBlue'] and head['daa']<p['beforeDaa']
      <=min(contract['round']['releaseFromDaa'],contract['round']['deadlineExclusiveDaa'],job['expiry']),
      'recorded restart crossed original native bounds')
 cap=min(700000,contract['policy']['feesPerServiceUnit'])
 need(inputs['maximumNativePayments']==101 and inputs['maximumFeePerPaymentSompi']==cap
      and inputs['maximumAllNativeFeeSompi']==101*cap and inputs['c1PacingIncluded'] is False
      and inputs['workerPrivateContentsRead'] is False and inputs['noAuthorityBeyondOriginalContracts'] is True,
      'recorded GC2 fee/service scope increased')
 need(len(cfg['panels'])==len(inputs['panels'])==3 and len({v['workerNode'] for v in cfg['panels']})==3,
      'recorded three Panel principals differ')
 expected_workers=[];expected_targets={str(F/'node-2/journal/common-fees-next.json')}
 for i,(panel,proof) in enumerate(zip(cfg['panels'],inputs['panels'],strict=True),1):
  native=load(d/f'panel-{i}/native-review.json');eid=native['enrollment']['enrollment'];node=panel['workerNode']
  actor=hashlib.sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+g.hx(panel['workerPublicKeyHex'],2592)).hexdigest()
  need(native['workerActor']==actor and proof==enrollment(rows,cfg['p2ProfileId'],bounds['registration'],job['slot'],eid,
       panel['workerPublicKeyHex'],cfg['modelClassId'],head,g),'recorded Panel admission/custody principal differs')
  target=str(F/f'node-{node}/journal/gc2-panel-worker.json');expected_targets.add(target)
  entry=next(v for v in inputs['files'] if v['target']==target)
  need(load(checked(entry['proposed']))=={'version':2,'genesis':head['genesis'],'profile':cfg['p2ProfileId'],
       'workerActor':actor,'workerSeed':panel['workerKeyPath'],'model':cfg['artifact']},'recorded Panel settings differ')
  expected_workers.append({'node':node,'actor':actor,'enrollment':eid})
 need(stage['workers']==expected_workers and len({v['actor'] for v in expected_workers})==3,'recorded Panel identities overlap')
 need(len(inputs['files'])==len(stage['files'])==4 and {v['target'] for v in inputs['files']}==expected_targets,
      'recorded GC2 install target set differs')
 for f in inputs['files']:
  pth=Path(f['target']);s=next(v for v in stage['files'] if v['target']==f['target']);proposed=checked(f['proposed'])
  need(f['proposed']==s['proposed'] and f['previous']==s['previous'] and f['proposedMeta']==row_meta(proposed)
       and f['previousMeta']==before['protected'][str(pth.parent)].get(pth.name)
       and proposed.is_relative_to(d/'worker-stage') and proposed.stat().st_size<=1048576
       and type(f['mode']) is int and f['mode']&0o022==0,'recorded installation file/metadata differs')
  need((s['previous'] is None)==(f['previousMeta'] is None),'recorded destination absence differs')
  if s['previous'] is not None:need(s['previous']=={'path':f['target'],'sha256':f['previousMeta']['sha256']},'recorded previous byte pin differs')
 cohort=module(COHORT,COHORT_SHA,'gc2_recorded_current_tb1_routes');tb1=inputs['tb1Prefix']
 need([v['node'] for v in tb1]==[1,2,3,4],'recorded four original TB1 fee prefixes required')
 peers={r['node']:snapshot_value(r['peers'],before) for r in tb1};fee_values={}
 for r in tb1:
  node=r['node'];value=snapshot_value(r['configuration'],before);fee_values[node]=value;route=r['route'];seat=route['seat']
  need(r['configuration']['file']['path']==str(F/f'node-{node}/journal/common-fees-next.json')
       and r['peers']['file']['path']==str(F/f'node-{node}/journal/successor-peers.json')
       and type(seat) is int and 0<=seat<4,'recorded physical TB1 paths/seat differ')
  body=g.required(rows,b'TB1/common-role/keys/v1/'+g.hx(cal['assignment'])+bytes([seat]),3045)
  public=body[261:2853];channel=hashlib.sha3_512(b'MISAKA/TB1/common-role/channel-key/v2'+public).hexdigest()
  need(body[260]==seat and route=={'node':node,'seat':seat,'publicKeyHex':public.hex(),'channelCommitment':channel,'endpoint':f'127.0.0.1:{38199+node}'},
       'recorded TB1 holder route differs from actual admitted keys')
  for other,cfg_ in peers.items():
   need(set(cfg_)=={'listen','endpoints'} and cfg_['listen']==f'127.0.0.1:{38199+other}'
        and (other==node or cfg_['endpoints'].get(channel)==route['endpoint']),'recorded original holder routing differs')
  entries=[v for v in value['entries'] if v['assignment']==cal['assignment']]
  need(entries==r['entries'] and [v['packet'] for v in entries]==cohort.packet_names(cal,seat,node)
       and all(v['outpoint']!='gc2-reservation' for v in entries),'recorded original61 physical duties differ')
 need(len({r['route']['seat'] for r in tb1})==4 and sum(len(r['entries']) for r in tb1)==61,'recorded original61 duties overlap')
 sponsor=cfg['sponsor'];key=g.hx(sponsor['publicKeyHex'],2592);script='000076c440'+hashlib.blake2b(key,digest_size=64,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'
 coin=load(checked(job['fundingReceipt']))['gc2']['ordinaryC1']['coin'];funding=load(d/'ordinaryC1-funding.json')
 need(sponsor['node']==2 and inputs['ordinaryC1Coin']==coin and inputs['sponsorScript']==script=='000076c440'+contract['booking']['sponsor']+'88a6'
      and funding['payer_seed']==sponsor['keyPath'] and funding['point']==coin['outpoint'] and funding['fee_cap']==700000
      and coin['utxoEntry']['scriptPublicKey']==script and coin['utxoEntry']['isCoinbase'] is False
      and coin['utxoEntry']['amount']>700000,'recorded original C1 sponsor authority differs')
 fee=next(v for v in inputs['files'] if v['kind']=='fees');base=load(F/'node-2/journal/common-fees.json')
 need(inputs['feeAppend']==validate_fee_append(fee_values[2],load(checked(fee['proposed'])),base,contract['slot'],token(coin['outpoint']),g),
      'recorded fee extension changes old authority or exact165+C1 routes')
 for row,node,path in [(inputs['sponsorCustody'],2,sponsor['keyPath'])]+[(r,panel['workerNode'],panel['workerKeyPath']) for r,panel in zip(inputs['custody'],cfg['panels'],strict=True)]:
  pth=Path(path);need(pth.parent==F/f'node-{node}/keys' and row=={'path':str(pth),'protected':before['protected'][str(pth.parent)][pth.name],
       'mode':'0600','privateContentsReadByInstallValidator':False} and row['protected']['bytes'] in (32,64,65,66),'recorded key custody differs')
 need(inputs['admissions']==[signed_admission(d/'plan-paid.json','plan',contract,head['genesis'],g,w),
      signed_admission(d/'deal-paid.json','funding',contract,head['genesis'],g,w)],'recorded paid admission bytes changed')
 need(inputs['artifact']==artifact_binding(c,cfg,before),'recorded admitted model artifact binding differs')
 status=inputs['nativeStatus'];coins=inputs['ordinaryC1Inventories'];histories=inputs['actualAdmissionHistory']
 raw_coins=inputs['rawOrdinaryC1Inventories']
 need(len(raw_coins)==4 and [canonical_inventory(v) for v in raw_coins]==coins,
      'retained raw native sponsor replies do not match canonical four-node inventories')
 need(len(status)==len(coins)==len(histories)==4 and all(v==status[0] for v in status)
      and all(v==coins[0] for v in coins) and all(v==histories[0] for v in histories)
      and all(v['available'] and v['found'] and json.loads(v['viewJson'])==stage['selectedFunding'] for v in status)
      and coin in coins[0] and stage['selectedFunding']['funded'] is True and stage['selectedFunding']['point']==head['block'],
      'recorded four-peer funding or original C1 coin evidence differs')
 need(inputs['originalServiceFunding']==original_fee_inventory(contract,coins[0],script,token(coin['outpoint'])),
      'recorded original native service fee inventory differs')
 validate_histories(inputs,g,w)
 return inputs

def validate_histories(inputs,g,w):
 for history in inputs['actualAdmissionHistory']:
  need(len(history)==5,'two native admissions and three Panels require exact ordinary history')
  for adm,h in zip(inputs['admissions'],history[:2],strict=True):
   txid=adm['transaction']['id'];chain=h['history'];accepted=h['accepted'];source=h['source']
   matches=[v['acceptingBlockHash'] for v in chain['acceptedTransactionIds'] if txid in v['acceptedTransactionIds']]
   need(h['transaction']==txid and not chain['removedChainBlockHashes'] and matches==[adm['authorization']['acceptedBlock']]
        and accepted['header']['hash']==matches[0] and accepted['verboseData']['isChainBlock']
        and accepted['header']['daaScore']==adm['authorization']['acceptedDaa'] and source['verboseData']['isChainBlock']
        and source['header']['hash']==accepted['verboseData']['selectedParentHash']
        and source['verboseData']['selectedParentHash']==adm['sourceParent'],'recorded PLAN6/DEAL2 selected acceptance differs')
   txs=[g.canonical_tx(t,w) for t in source['transactions'] if t['subnetworkId']==w.LIFECYCLE]
   txs=[t for t in txs if t['id']==txid];need(len(txs)==1 and w.encode(txs[0])==w.encode(adm['transaction']),'recorded native paid bytes differ')
  for panel,h in zip(inputs['panels'],history[2:],strict=True):
   origin=panel['origin'];source=h['source'];accepted=h['accepted'];chain=h['history']
   need(h['enrollment']==panel['enrollment'] and source['header']['hash']==origin['source']
        and accepted['header']['hash']==origin['accepted']['block'] and source['verboseData']['isChainBlock']
        and accepted['verboseData']['isChainBlock'] and accepted['verboseData']['selectedParentHash']==origin['selectedParent']
        and accepted['header']['daaScore']==origin['accepted']['daa'] and accepted['header']['blueScore']==origin['accepted']['blue'],
        'recorded Panel selected acceptance locator differs')
   tx=g.canonical_tx(source['transactions'][origin['index']],w)
   need(tx['id']==origin['transaction'] and hashlib.sha256(bytes.fromhex(tx['payload'])).hexdigest()==panel['packetSha256'],
        'recorded native Panel signed payload differs')
   matches=[v['acceptingBlockHash'] for v in chain['acceptedTransactionIds'] if tx['id'] in v['acceptedTransactionIds']]
   need(not chain['removedChainBlockHashes'] and matches==[origin['accepted']['block']],'recorded Panel is not ordinarily accepted exactly once')

def validate_file_result(before,after,files,rows,owner):
 need(len(files)==len(rows)==4 and {r['target'] for r in rows}=={f['target'] for f in files},'exact typed four-file result required')
 changes={};additions={}
 for f in files:
  r=next(x for x in rows if x['target']==f['target']);p=Path(f['target'])
  need(r['proposed']==f['proposed'] and r['installed']=={'path':f['target'],'sha256':f['proposedMeta']['sha256']},'installed GC2 bytes differ')
  need(after[str(p.parent)].get(p.name)==f['proposedMeta'],'actual GC2 target absent or changed after installation')
  if f['previousMeta'] is None:
   need(r['previousArchive'] is None and before[str(p.parent)].get(p.name) is None,'new Panel config unexpectedly replaced a file')
   additions[f['target']]=f['proposedMeta']
  else:
   archive=checked(r['previousArchive']);need(row_meta(archive)==f['previousMeta'] and before[str(p.parent)].get(p.name)==f['previousMeta'],
       'GC2 previous config archive/protected bytes differ');changes[f['target']]=f['proposedMeta']
 owner.preserve(before,after,replacements=changes,declared_additions=additions)
 return {'replacements':changes,'additions':additions}
