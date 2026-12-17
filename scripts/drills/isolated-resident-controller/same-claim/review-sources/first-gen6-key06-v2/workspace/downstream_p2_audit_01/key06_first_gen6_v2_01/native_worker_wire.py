#!/opt/homebrew/bin/python3
"""Strict, read-only codec for native ordinary holder journal transactions.
This mirrors pinned native Borsh/hash definitions; it never signs, submits or
claims independent ML-DSA verification. Four native peers must also validate
the exact mempool bytes, and the pacer must retain selected acceptance proof.
Unknown fields, variants, lengths, noncanonical scripts and trailing bytes stop.
"""
from __future__ import annotations
import copy, hashlib, json, re, struct
from pathlib import Path

MAX_BYTES=16<<20
MAX_IO=64
MAX_SCRIPT=8192
SIG=4627;KEY=2592
LIFECYCLE='4b'+'00'*19
CORE_KEYS={'version','inputs','outputs','lockTime','subnetworkId','gas','payload','mass','id'}
PINS_PATH=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/native-worker-wire-source-pins.json')
PINS_SHA='cf13832edc5b8a9688a19134fba07fc788ba588e1e495fecc8ba5484f6a30de3'

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(raw):return hashlib.sha256(raw).hexdigest()
def digest(raw):return hashlib.blake2b(raw,digest_size=64).digest()
def integer(value,bits):
 need(type(value) is int and 0<=value<(1<<bits),'noncanonical unsigned integer');return value
def u8(v):return integer(v,8).to_bytes(1,'little')
def u16(v):return integer(v,16).to_bytes(2,'little')
def u32(v):return integer(v,32).to_bytes(4,'little')
def u64(v):return integer(v,64).to_bytes(8,'little')
def hexbytes(value,length=None,maximum=MAX_BYTES):
 need(isinstance(value,str) and len(value)%2==0 and len(value)<=2*maximum
      and re.fullmatch('[0-9a-f]*',value) is not None,'noncanonical/oversized hex bytes')
 raw=bytes.fromhex(value)
 if length is not None:need(len(raw)==length,'fixed native byte width differs')
 return raw
def vector(raw):need(len(raw)<=MAX_BYTES,'native byte vector too large');return u32(len(raw))+raw
def text(value):
 need(isinstance(value,str) and len(value)<=512 and '\x00' not in value,'invalid native string')
 return vector(value.encode('utf-8'))
def point(v):
 need(set(v)=={'transactionId','index'},'native outpoint fields differ')
 return hexbytes(v['transactionId'],64)+u32(v['index'])
def spk(value):
 raw=hexbytes(value,maximum=MAX_SCRIPT+2);need(len(raw)>=2,'truncated script version')
 return int.from_bytes(raw[:2],'big'),raw[2:]
def spk_borsh(value):
 version,script=spk(value);return u16(version)+vector(script)
def utxo(v):
 need(set(v)=={'amount','scriptPublicKey','blockDaaScore','isCoinbase'}
      and type(v['isCoinbase']) is bool,'native UTXO fields differ')
 return u64(v['amount'])+spk_borsh(v['scriptPublicKey'])+u64(v['blockDaaScore'])+u8(int(v['isCoinbase']))

def core(value):
 need(isinstance(value,dict) and set(value)<=CORE_KEYS|{'verboseData'}
      and CORE_KEYS-{'id'}<=set(value),'native RPC transaction fields differ')
 result={k:copy.deepcopy(value[k]) for k in CORE_KEYS-{'id'}}
 verbose=value.get('verboseData')
 txid=value.get('id') or (verbose or {}).get('transactionId')
 need(txid is not None,'native transaction ID missing');hexbytes(txid,64);result['id']=txid
 if verbose is not None and verbose.get('transactionId') is not None:
  need(verbose['transactionId']==txid,'verbose transaction ID differs')
 need(type(result['inputs']) is list and type(result['outputs']) is list
      and len(result['inputs'])<=MAX_IO and len(result['outputs'])<=MAX_IO,'bounded native IO count required')
 for inp in result['inputs']:
  need(set(inp)<= {'previousOutpoint','signatureScript','sequence','sigOpCount','verboseData'}
       and {'previousOutpoint','signatureScript','sequence','sigOpCount'}<=set(inp),'native input fields differ')
  inp.pop('verboseData',None)
 for out in result['outputs']:
  need(set(out)<={'value','scriptPublicKey','verboseData'} and {'value','scriptPublicKey'}<=set(out),'native output fields differ')
  out.pop('verboseData',None)
 return result

def transaction_id(value):
 t=core(value);need(t['subnetworkId']!='01'+'00'*19,'coinbase is outside ordinary worker scope')
 raw=u16(t['version'])+u64(len(t['inputs']))
 for i in t['inputs']:
  raw+=point(i['previousOutpoint'])+u64(0)+u64(i['sequence'])
 raw+=u64(len(t['outputs']))
 for o in t['outputs']:
  version,script=spk(o['scriptPublicKey'])
  raw+=u64(o['value'])+u16(version)+u64(len(script))+script
 payload=hexbytes(t['payload'])
 raw+=u64(t['lockTime'])+hexbytes(t['subnetworkId'],20)+u64(t['gas'])+u64(len(payload))+payload
 return hashlib.blake2b(raw,digest_size=64,key=b'TransactionID64').hexdigest()

def encode(value,*,verify_id=True):
 t=core(value)
 if verify_id:need(transaction_id(t)==t['id'],'native cached transaction ID is stale')
 raw=u16(t['version'])+u32(len(t['inputs']))
 for i in t['inputs']:
  raw+=point(i['previousOutpoint'])+vector(hexbytes(i['signatureScript'],maximum=MAX_SCRIPT))+u64(i['sequence'])+u8(i['sigOpCount'])
 raw+=u32(len(t['outputs']))
 for o in t['outputs']:raw+=u64(o['value'])+spk_borsh(o['scriptPublicKey'])
 raw+=u64(t['lockTime'])+hexbytes(t['subnetworkId'],20)+u64(t['gas'])+vector(hexbytes(t['payload']))+u64(t['mass'])+hexbytes(t['id'],64)
 need(len(raw)<=MAX_BYTES-64,'signed native byte budget exceeded');return raw

class Reader:
 def __init__(self,raw):
  need(isinstance(raw,bytes) and len(raw)<=MAX_BYTES,'bounded native bytes required');self.raw=raw;self.pos=0
 def take(self,n):
  need(type(n) is int and 0<=n<=len(self.raw)-self.pos,'truncated native field')
  r=self.raw[self.pos:self.pos+n];self.pos+=n;return r
 def uint(self,n):return int.from_bytes(self.take(n),'little')
 def vec(self,maximum=MAX_BYTES):
  n=self.uint(4);need(n<=maximum,'oversized native vector');return self.take(n)
 def count(self):
  n=self.uint(4);need(n<=MAX_IO,'oversized native IO count');return n
 def script(self):return self.uint(2).to_bytes(2,'big').hex()+self.vec(MAX_SCRIPT).hex()
 def finish(self):need(self.pos==len(self.raw),'trailing native bytes')

def decode(raw):
 r=Reader(raw);t={'version':r.uint(2),'inputs':[],'outputs':[]}
 for _ in range(r.count()):
  t['inputs'].append({'previousOutpoint':{'transactionId':r.take(64).hex(),'index':r.uint(4)},
   'signatureScript':r.vec(MAX_SCRIPT).hex(),'sequence':r.uint(8),'sigOpCount':r.uint(1)})
 for _ in range(r.count()):t['outputs'].append({'value':r.uint(8),'scriptPublicKey':r.script()})
 t.update(lockTime=r.uint(8),subnetworkId=r.take(20).hex(),gas=r.uint(8),payload=r.vec().hex(),mass=r.uint(8),id=r.take(64).hex())
 r.finish();need(encode(t)==raw,'native Borsh roundtrip differs');return t

def signed_record(raw):
 need(64<len(raw)<=MAX_BYTES and digest(raw[64:])==raw[:64],'native signed-journal checksum differs')
 return decode(raw[64:])

def action_id(genesis,assignment,name):
 return digest(vector(b'MISAKA/autonomous/funded-action/v1')+hexbytes(genesis,64)+hexbytes(assignment,64)+text(name)).hex()

def canonical_payer(t):
 need(len(t['inputs'])==1,'ordinary holder carrier requires one fee input')
 s=hexbytes(t['inputs'][0]['signatureScript'],maximum=MAX_SCRIPT)
 need(len(s)==3+SIG+1+3+KEY and s[:3]==b'\x4d'+u16(SIG+1)
      and s[3+SIG]==1 and s[4+SIG:7+SIG]==b'\x4d'+u16(KEY),
      'noncanonical native ML-DSA-87/SIG_HASH_ALL script')
 key=s[7+SIG:]
 address=hashlib.blake2b(key,digest_size=64,key=b'kaspa-pq-v2/address/mldsa87').digest()
 return {'publicKeySha256':sha(key),'scriptPublicKey':(b'\x00\x00\x76\xc4\x40'+address+b'\x88\xa6').hex()}

def authority_binding(t,checkpoint,assignment,name,cap,coin):
 unsigned=copy.deepcopy(t)
 for inp in unsigned['inputs']:inp['signatureScript']=''
 unsigned['id']=transaction_id(unsigned)
 return (hexbytes(checkpoint['genesis'],64)+hexbytes(checkpoint['params'],32)+hexbytes(checkpoint['schedule'],32)
   +hexbytes(assignment,64)+text(name)+u64(cap)+point(coin['outpoint'])+utxo(coin['utxoEntry'])+encode(unsigned))

def public_file(path,maximum):
 p=Path(path)
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p
      and p.stat().st_size<=maximum,'missing/unsafe/oversized native journal')
 raw=p.read_bytes();need(len(raw)<=maximum,'native journal changed extent')
 return raw,{'path':str(p),'sha256':sha(raw),'bytes':len(raw)}

def verify_journal(value,checkpoint,entry,coin,payer_script,journal):
 t=core(value);need(t['version']==0 and t['subnetworkId']==LIFECYCLE
      and t['lockTime']==t['gas']==0 and len(t['inputs'])==len(t['outputs'])==1,
      'carrier is outside the native named ordinary worker shape')
 inp=t['inputs'][0];out=t['outputs'][0];point_token=lambda p:p['transactionId']+':'+str(p['index'])
 need(inp['sequence']==(1<<64)-1 and inp['sigOpCount']==1 and inp['previousOutpoint']==coin['outpoint']
      and entry['outpoint']==point_token(coin['outpoint']),'native worker funding point changed')
 need(coin['utxoEntry']['isCoinbase'] is False and coin['utxoEntry']['scriptPublicKey']==out['scriptPublicKey']==payer_script,
      'native worker fee input/change owner differs')
 cap=entry['maximumFeeSompi'];need(cap==700000,'native worker fee cap differs')
 fee=coin['utxoEntry']['amount']-out['value'];need(0<fee<=cap and out['value']>0,'native worker fee exceeds exact budget')
 payer=canonical_payer(t);need(payer['scriptPublicKey']==payer_script,'canonical fee signer does not own the source coin')
 action=action_id(checkpoint['genesis'],entry['assignment'],entry['packet']);j=Path(journal)
 body=encode(t)
 signed,signed_ref=public_file(j/('funded-action-'+action+'.signed'),MAX_BYTES)
 need(encode(signed_record(signed))==body,'four-peer RPC bytes differ from retained native signed transaction')
 intent,intent_ref=public_file(j/('funded-action-'+action+'.intent'),64)
 need(intent==digest(authority_binding(t,checkpoint,entry['assignment'],entry['packet'],cap,coin)),
      'native action intent differs from actual params, schedule, duty, coin, cap or unsigned body')
 txid=coin['outpoint']['transactionId'];index=coin['outpoint']['index']
 legacy,legacy_ref=public_file(j/f'common-fee-{txid}-{index}.borsh',MAX_BYTES)
 need(legacy==body,'legacy native signed outbox differs')
 lock,lock_ref=public_file(j/f'common-fee-{txid}-{index}',64)
 need(lock==digest(hexbytes(t['payload'])),'native fee packet reservation differs')
 return {'txid':t['id'],'nativeBorshSha256':sha(body),'nativeBorshBytes':len(body),'action':action,
  'assignment':entry['assignment'],'packet':entry['packet'],'input':coin,'feeSompi':fee,
  'maximumFeeSompi':cap,'payer':payer,'journal':[signed_ref,intent_ref,legacy_ref,lock_ref],
  'localCryptographicSignatureVerification':False,'requiresAllFourNativeMempoolAndSelectedAcceptance':True}

def validate_source(candidate):
 raw,reference=public_file(PINS_PATH,100000);need(reference['sha256']==PINS_SHA,'native codec source pin document changed')
 pins=json.loads(raw);manifest_path=Path(candidate['manifest']['path'])
 need(sha(manifest_path.read_bytes())==candidate['manifest']['sha256'],'candidate source manifest changed')
 manifest=json.loads(manifest_path.read_bytes())
 need(pins['schema']=='same-claim-native-worker-wire-source-pins-v1'
      and all(manifest.get(name)==digest_ for name,digest_ in pins['files'].items()),
      'candidate native wire/hash/journal definitions differ from audited codec')
 return {'codec':{'path':str(Path(__file__).resolve()),'sha256':sha(Path(__file__).read_bytes())},
         'sources':{'path':str(PINS_PATH),'sha256':PINS_SHA},'candidateManifest':candidate['manifest']}

def pure_tests():
 zero='00'*64
 t={'version':0,'inputs':[],'outputs':[],'lockTime':0,'subnetworkId':'00'*20,'gas':0,'payload':'','mass':0,'id':zero}
 vectors=[
 ('de3dff94f79e131bec78363ee62be24fd960127034c8286f0efcbfd7b4d130ae3419970442a0e84532eec6fa67ce01793ce2569e23ba129ab033273c9e65142d',copy.deepcopy(t)),
 ]
 t['version']=1;t['inputs']=[{'previousOutpoint':{'transactionId':zero,'index':2},'signatureScript':'0102','sequence':7,'sigOpCount':5}]
 vectors.append(('48cf43b5bdb7e834e13d1d55bd1f8dfbefd96b160d78d08ec8879a6b80d56db7e466cd83d6e5895025351536348aab444ab10e6fc2028e5ad81bd4bcc9bbf8fb',copy.deepcopy(t)))
 t['outputs']=[{'value':1564,'scriptPublicKey':'00070102030405'}]
 vectors.append(('5e3ad73a2349bd603be1a131e64a8bb85388bf0e4dccc3a61e95b9047db6413ca8c8db52655e24eb59e723561fe95bd9a86ff94decbafa33add864cc75045f3b',copy.deepcopy(t)))
 t.update(version=2,lockTime=54,gas=3)
 vectors.append(('727d3917c2abf660ed55b9b5c68da2938b8f94227b4b9e605b5e736cdb9d60fc36775b5097b44afc909f4a1bff7cc36c0821dbc0fa36a4b300165124854bfe51',copy.deepcopy(t)))
 for expected,tx in vectors:
  tx['id']=expected;need(transaction_id(tx)==expected,'native transaction ID golden vector differs')
  body=encode(tx);need(decode(body)==tx and signed_record(digest(body)+body)==tx,'native wire roundtrip differs')
  for invalid in (body+b'\x00',body[:-1],body[:2]+u32(MAX_IO+1)+body[6:]):
   try:decode(invalid)
   except RuntimeError:pass
   else:raise AssertionError('invalid native Borsh accepted')
  try:signed_record(bytes(64)+body)
  except RuntimeError:pass
  else:raise AssertionError('bad journal checksum accepted')
