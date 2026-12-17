#!/opt/homebrew/bin/python3
"""Read-only bounded projections of actual native SignedStage files.
Syntax and transport binding only. Native four-peer template/admission and
selected acceptance remain mandatory; this does not verify inner signatures.
"""
from __future__ import annotations
import copy,hashlib,json,subprocess
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
PINS=E/'native-paid-stage-source-pins-v1.json';PINS_SHA='a0f4da6675e94e54da40ae06f6fe209842cfea1f58579dad11bcbef49f14cb11'
MAX_BYTES=16<<20

def need(ok,why):
 if not ok:raise RuntimeError(why)
def strict_pairs(rows):
 value={}
 for key,item in rows:
  need(key not in value,'duplicate native JSON field');value[key]=item
 return value
def read(path):
 path=Path(path);need(path.is_absolute() and path.is_file() and not path.is_symlink()
  and path.resolve(strict=True)==path and path.stat().st_size<=MAX_BYTES,'unsafe/oversized native stage')
 raw=path.read_bytes();need(len(raw)<=MAX_BYTES,'native stage changed extent')
 value=json.loads(raw,object_pairs_hook=strict_pairs,parse_constant=lambda _:need(False,'non-finite native JSON value'))
 return value,{'path':str(path),'sha256':hashlib.sha256(raw).hexdigest()}
def validate_source(candidate):
 pins,ref=read(PINS);need(ref['sha256']==PINS_SHA and pins['commit']==candidate['commit'],'native paid stage source pin differs')
 manifest=Path(candidate['manifest']['path']);need(hashlib.sha256(manifest.read_bytes()).hexdigest()==candidate['manifest']['sha256'],'candidate manifest changed')
 actual=json.loads(manifest.read_bytes())
 for name,digest in pins['files'].items():
  need(actual[name]==digest,'native paid stage file differs from fixed candidate: '+name)
  raw=subprocess.check_output(['git','-C',pins['source'],'show',pins['commit']+':'+name])
  need(hashlib.sha256(raw).hexdigest()==digest,'immutable native paid stage Git blob differs')
 return {'sourcePins':ref,'commit':pins['commit'],'files':pins['files']}
def hash64(value,w):
 raw=w.hexbytes(value,64);need(raw!=bytes(64),'zero native identity');return value
def reference(payload,w):
 need(payload[:8] in (b'MOE2REF1',b'MOE2REF2'),'unknown paid job reference')
 need((payload[:8]==b'MOE2REF1' and len(payload)==240)
      or (payload[:8]==b'MOE2REF2' and 240<len(payload)<=240+16384),'paid job reference framing differs')
 return {'claim':hash64(payload[8:72].hex(),w),'attempt':payload[72:104].hex(),
  'close':hash64(payload[104:168].hex(),w),'slot':int.from_bytes(payload[168:176],'big'),
  'reservation':hash64(payload[176:240].hex(),w),'contextSha256':hashlib.sha256(payload[240:]).hexdigest() if len(payload)>240 else None,
  'contextBytes':len(payload)-240}
def exec_projection(payload,parent,w):
 need(len(payload)>=563 and payload[:8]==b'TB1EXC01' and payload[152]==0,'invalid common EXEC prefix/purpose')
 le=lambda a,b:int.from_bytes(payload[a:b],'little')
 round_={'chain':payload[8:72].hex(),'roster':payload[72:136].hex(),'epoch':le(136,144),'logicalRound':le(144,152),
  'schedule':payload[153:217].hex(),'closeBlue':le(217,225),'releaseFromDaa':le(225,233),'deadlineExclusiveDaa':le(233,241)}
 need(round_['releaseFromDaa']<round_['deadlineExclusiveDaa'],'EXEC native release/deadline order differs')
 rd=(b'MISAKA/private/TB1/BGW-PQ/round/v1'+payload[8:136]+round_['epoch'].to_bytes(8,'big')+b'\x04EXEC'
  +round_['logicalRound'].to_bytes(8,'big')+payload[153:217]+round_['closeBlue'].to_bytes(8,'big')
  +round_['releaseFromDaa'].to_bytes(8,'big')+round_['deadlineExclusiveDaa'].to_bytes(8,'big'))
 round_id=hashlib.sha3_512(rd).digest()
 marker=hashlib.sha3_512(b'MISAKA/private/TB1/mining-freeze/v1'+round_id+payload[241:305]
  +w.hexbytes(parent,64)+payload[305:433]).hexdigest()
 count=int.from_bytes(payload[561:563],'big');need(1<=count<=64,'empty/oversized paid EXEC record set')
 r=w.Reader(payload[563:]);records=[]
 for _ in range(count):
  slot=int.from_bytes(r.take(8),'big');funding=r.take(64).hex();size=int.from_bytes(r.take(2),'big')
  need(1<=size<=16384,'oversized signed registration context');context=r.take(size);owner=r.take(w.SIG);flag=r.take(1)[0]
  need(flag in (0,1) and (flag==1 or size<=4096),'unknown or missing native quote consent')
  consent=r.take(w.SIG) if flag else None
  need(not records or records[-1]['slot']<slot,'native EXEC slots not strictly ordered')
  records.append({'slot':slot,'fundingReference':funding,'contextSha256':hashlib.sha256(context).hexdigest(),
   'contextBytes':size,'ownerSignatureSha256':hashlib.sha256(owner).hexdigest(),
   'quoteConsentSha256':hashlib.sha256(consent).hexdigest() if consent else None})
 r.finish()
 return {'round':round_,'roundId':round_id.hex(),'marker':marker,'preparation':payload[433:497].hex(),
  'qualifiedRounds':payload[497:561].hex(),'records':records,'contextSemanticsRequireNativeTemplate':True}
def terms(value,w):
 need(isinstance(value,dict) and set(value)=={'claim','marker','deadlineExclusive'},'unknown native stage terms')
 w.integer(value['deadlineExclusive'],64);need(value['deadlineExclusive']>0,'zero native stage deadline')
 hash64(value['claim'],w);hash64(value['marker'],w);return value

def inspect(value,w):
 fields={'genesis','pinned_block','source_parent','transactions','common_panel_close','g14_approval','public_final'}
 need(isinstance(value,dict) and set(value)<=fields and {'genesis','pinned_block','source_parent','transactions'}<=set(value),
      'unknown/incomplete native SignedStage fields')
 for key in ('genesis','pinned_block','source_parent'):hash64(value[key],w)
 need(value['pinned_block']!=value['source_parent'] and value.get('common_panel_close') is None,'paid stage is not a supported independent group')
 need(isinstance(value['transactions'],list) and 2<=len(value['transactions'])<=16,'bounded native paid group required')
 txs=[];points=[];ids=[]
 for wire in value['transactions']:
  item=copy.deepcopy(wire);given=item.get('id') or (item.get('verboseData') or {}).get('transactionId');item['id']=given or '00'*64
  calculated=w.transaction_id(item);need(given is None or given==calculated,'signed native stage ID differs')
  item['id']=calculated;tx=w.core(item);w.encode(tx)
  need(tx['subnetworkId']==w.LIFECYCLE and len(tx['inputs'])==1,'paid group requires one native fee input per lifecycle carrier')
  w.canonical_payer(tx);ids.append(tx['id']);points.append(w.point(tx['inputs'][0]['previousOutpoint']));txs.append(tx)
 need(len(set(ids))==len(ids) and len(set(points))==len(points),'paid group repeats a transaction or funding point')
 payload=[w.hexbytes(tx['payload']) for tx in txs];tags=[p[:8] for p in payload]
 need(all(len(p)>=8 for p in payload),'truncated paid lifecycle tag')
 g14=value.get('g14_approval');final=value.get('public_final');need(not(g14 is not None and final is not None),'conflicting native paid terms')
 job=None;closure=None;marker=None;deadline=None;claim=None;local=False
 if tags[0]==b'TB1EXC01':
  need(g14 is None and final is None,'EXEC has foreign terms');closure=exec_projection(payload[0],value['pinned_block'],w)
  rest=tags[1:];programs=0
  while programs<len(rest) and rest[programs]==b'FOW1MP01':programs+=1
  need(1<=programs<=len(closure['records']) and len(rest)-programs<=3 and all(tag==b'TB1PAY01' for tag in rest[programs:]),
       'EXEC program/payee group differs')
  kind='exec';marker=closure['marker'];deadline=closure['round']['releaseFromDaa'];local=True
 else:
  refs=[p for p in payload if p[:8] in (b'MOE2REF1',b'MOE2REF2')];need(len(refs)==1,'exact one paid job reference required')
  job=reference(refs[0],w);claim=job['claim']
  if tags[0]==b'TB1ORG01':
   need(len(txs)==4 and tags[1]==b'MOE2REF2' and tags[2:]==[b'FOW1PR01',b'G14SUP02'] and g14 is None and final is None,
        'existing P2 Original4 group differs')
   kind='original';marker=claim;local=True
  elif tags[0]==b'TB1RPL01':
   need(len(txs) in (2,3) and len(payload[0])==8+w.KEY+w.SIG and tags[1]==b'MOE2REF1'
        and (len(txs)==2 or tags[2]==b'G14LOT01') and final is None,'G14 group framing differs')
   t=terms(g14,w);need(t['claim']==claim,'G14 terms change claim');kind='g14';marker=t['marker'];deadline=t['deadlineExclusive'];local=len(txs)==2
  elif payload[0]==b'FOW1FN01':
   need(len(txs)==3 and tags[1]==b'MOE2REF1' and tags[2]==b'TB1QFW01' and len(payload[2])>8 and g14 is None,'Final group framing differs')
   t=terms(final,w);need(t['claim']==claim,'Final terms change claim');kind='final';marker=t['marker'];deadline=t['deadlineExclusive'];local=True
  elif payload[0]==b'MOE3PAY1':
   need(len(txs)==3 and tags[1] in (b'MOE2REF1',b'MOE2REF2') and tags[2]==b'TB1QFW01' and len(payload[2])>8
        and g14 is None and final is None,'MOE3 award group differs')
   kind='award'
  else:raise RuntimeError('unknown native paid group family')
 return {'kind':kind,'genesis':value['genesis'],'pinnedBlock':value['pinned_block'],'sourceParent':value['source_parent'],
  'claim':claim,'job':job,'exec':closure,'marker':marker,'deadlineExclusiveDaa':deadline,'transactionIds':ids,
  'transactions':txs,'legacyLocalPaidPacketSupported':local,'semanticAdmissionVerified':False}

def coinbase_marker(transaction,w):
 raw=w.hexbytes(transaction['payload']);need(len(raw)>=19,'truncated native coinbase payload')
 at=19+raw[18];need(at<=len(raw),'truncated native coinbase script');extra=raw[at:]
 if len(extra)==64:return extra.hex()
 if extra.endswith(b'PXA2'):
  need(len(extra)>=6,'truncated native EXEC anchor');length=int.from_bytes(extra[-6:-4],'little');need(length<=len(extra)-6,'EXEC anchor extent exceeds payload')
  body=extra[-6-length:-6];extra=extra[:-6-length]
  need(len(body)>=70 and body[0]==1 and 1<=body[1]<=8 and len(body)==70+64*body[1],'unknown native EXEC anchor shape')
  heads=[body[2+64*i:66+64*i] for i in range(body[1])];need(all(a<b for a,b in zip(heads,heads[1:])),'noncanonical EXEC anchor heads')
 return extra.hex() if len(extra)==64 else None
