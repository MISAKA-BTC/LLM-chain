#!/opt/homebrew/bin/python3
"""Exact read-only scope for retained native same-Claim background CLI processes.
This authorizes only an operator-scan exception for the listed actual processes.
It never authorizes a transaction, signature, permit, stage packet or restart.
"""
from __future__ import annotations
import argparse,copy,ctypes,datetime,fcntl,hashlib,importlib.util,json,os,re,shlex,subprocess,sys,types
from contextlib import ExitStack,closing
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
OWNER=E/'restart_same_claim_cohort_locks_v6.py'
OWNER_SHA='522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86'
ORCHESTRATOR=E/'same_claim_orchestrator_v2.py'
ORCHESTRATOR_SHA='6cd93dc91a0b7077ae4ba285c4ec256128daa6d4d934cd3aec3c0eab9b573840'
ROLES={'mine-series','g14-worker-1','g14-worker-2','g14-worker-3','final-worker','award-worker'}
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact immutable public reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical public reference')
 return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def module():
 p=checked({'path':str(OWNER),'sha256':OWNER_SHA});s=importlib.util.spec_from_file_location('paid_observer_runtime',p)
 m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def within(path,root,exists=False):
 p=Path(path);need(p.is_absolute() and p.is_relative_to(root) and not p.is_symlink()
  and p.resolve(strict=exists)==p,'observer path is not canonical within this series')
 return p
def ancestor(older,current):
 for _ in range(64):
  if current==older:return
  value=load(checked(current))
  need(value['schema']=='same-claim-current-runtime-context-v1','observer belongs to an unrelated runtime')
  current=value['predecessorContext']
 raise RuntimeError('observer runtime ancestry exceeds reviewed bound')
def command_prefix(c,config,node):
 need(node in range(1,5),'invalid observer native node')
 top=load(checked(c['topology']));argv=top['node'][0]['argv'];i=argv.index('--gc2-isolated-profile')
 profile={'path':argv[i+1],'sha256':argv[i+2]}
 need(config['cli']==c['cliBinary'] and config['genesis']==c['observed']['checkpoint']['genesis']
      and config['paidProfileArgs']==top['profile'][1:] and config['p2Profile']==profile
      and config['capacity']==c['installedCapacity'] and c['installedCapacity'] is not None,
      'observer CLI/base/capacity profile differs from actual runtime')
 checked(profile);checked(config['capacity'])
 return [c['cliBinary']['path'],'--network','devnet-1','--output','json','--rpc',f'127.0.0.1:{38129+node}',
  '--paid-devnet-profile',*config['paidProfileArgs'],'--gc2-isolated-profile',profile['path'],profile['sha256'],
  '--gc2-capacity',config['capacity']['path'],config['capacity']['sha256']]
def public_environment(pid,driver):
 need(sys.platform=='darwin' and type(pid) is int and pid>0,'Darwin process required')
 libc=ctypes.CDLL(None,use_errno=True);mib=(ctypes.c_int*3)(1,49,pid);size=ctypes.c_size_t()
 need(libc.sysctl(mib,3,None,ctypes.byref(size),None,0)==0 and 4<size.value<=16*1024*1024,'cannot size observer environment')
 raw=ctypes.create_string_buffer(size.value)
 need(libc.sysctl(mib,3,raw,ctypes.byref(size),None,0)==0,'cannot read observer environment')
 raw=raw.raw[:size.value];need(raw.endswith(b'\0'),'truncated observer environment')
 argc=int.from_bytes(raw[:4],sys.byteorder,signed=True);need(0<argc<=len(raw)-4,'invalid observer argc')
 end=raw.find(b'\0',4);need(end>=4,'truncated observer executable');offset=end+1
 while offset<len(raw) and raw[offset]==0:offset+=1
 for _ in range(argc):
  end=raw.find(b'\0',offset);need(end>=offset,'truncated observer argv');offset=end+1
 result={}
 for entry in raw[offset:].split(b'\0'):
  key,sep,value=os.fsdecode(entry).partition('=')
  if not sep or re.fullmatch('[A-Z_][A-Z0-9_]*',key) is None:continue
  need(not key.startswith(driver.PROTOCOL_PREFIXES),'native observer contains a protocol environment override: '+key)
  if key in driver.BASE_ENV|{'RUST_MIN_STACK'}:
   need(key not in result or result[key]==value,'ambiguous public observer environment');result[key]=value
 need(result.get('RUST_MIN_STACK') in (None,'67108864'),'unreviewed observer thread stack override')
 return result
def process_record(c,pid):
 d=c['driver'];argv=d.process_command(pid)
 if argv is None:return None
 binary=checked(c['cliBinary'])
 mapped=subprocess.check_output(['/usr/sbin/lsof','-nP','-a','-p',str(pid),'-d','txt','-Fn'],text=True).splitlines()
 need('n'+str(binary) in mapped,'observer mapped executable differs')
 lines=subprocess.check_output(['/usr/sbin/lsof','-nP','-a','-p',str(pid),'-d','cwd','-Fn'],text=True).splitlines()
 dirs=[v[1:] for v in lines if v.startswith('n')];need(len(dirs)==1,'observer cwd ambiguous')
 identity=d.process_fields(pid)
 locale_env=dict(os.environ);locale_env.update(LC_ALL='C',LANG='C')
 c_started=subprocess.check_output(['/bin/ps','-p',str(pid),'-o','lstart='],text=True,env=locale_env).strip()
 stamp=re.fullmatch(r'[A-Za-z]{3}\s+([A-Za-z]{3})\s+([0-9]{1,2})\s+([0-9]{2}):([0-9]{2}):([0-9]{2})\s+([0-9]{4})',c_started)
 months=('Jan','Feb','Mar','Apr','May','Jun','Jul','Aug','Sep','Oct','Nov','Dec')
 need(stamp is not None and stamp[1] in months,'unexpected C-locale observer start format')
 start_unix=datetime.datetime(int(stamp[6]),months.index(stamp[1])+1,int(stamp[2]),int(stamp[3]),int(stamp[4]),int(stamp[5])).timestamp()
 need(d.process_fields(pid)==identity and d.process_command(pid)==argv,'observer identity changed during locale-independent start read')
 return {'pid':pid,'argv':argv,'cwd':dirs[0],'environment':public_environment(pid,d),
         'mappedExecutable':str(binary),'binarySha256':c['cliBinary']['sha256'],**identity,
         'startUnixSeconds':start_unix,'startCLocale':c_started}
def receipt_scope(c,receipt_ref,series_ref):
 checked({'path':str(ORCHESTRATOR),'sha256':ORCHESTRATOR_SHA})
 receipt_path=checked(receipt_ref);r=load(receipt_path);cfg=load(checked(series_ref));root=Path(cfg['run'])
 need(root.is_absolute() and root.is_relative_to(E) and root.resolve(strict=True)==root and root.is_dir(),'series root differs')
 need(r['schema']=='same-claim-native-observer-process-v1' and r['state']=='started'
      and r['role'] in ROLES and r['context']==series_ref and r['cli']==c['cliBinary']
      and r['selectedAcceptanceVerified'] is False and r['operatorScanExceptionGranted'] is False,
      'actual retained native observer receipt required')
 ancestor(r['runtimeContext'],c['contextRef']);need(cfg['runtimeContext']==r['runtimeContext'],'observer config/runtime lineage differs')
 within(receipt_path,root,True);scope=load(checked(r['scope']));intent=load(checked(r['intent']))
 need(scope['schema']=='same-claim-native-observer-scope-v1'
      and all(scope[k]==r[k] for k in ('context','runtimeContext','cli','role','node','argv','source','intent'))
      and scope['operatorScanExceptionGranted'] is False and scope['pacerScopeReviewStillRequired'] is True,
      'native observer scope differs from actual process receipt')
 doc=load(checked(scope['command']));index=scope['commandIndex']
 need(doc['context']==series_ref and type(index) is int and 0<=index<len(doc['commands']),'observer command document differs')
 cmd=doc['commands'][index]
 need(cmd['name']==r['role'] and cmd['node']==r['node'] and cmd['argv']==r['argv'] and cmd['background'] is True
      and cmd.get('stdinSeedFile') is None and intent['kind']=='mutation-intent' and intent['command']==scope['command']
      and intent['index']==index and intent['argv']==r['argv'] and intent['node']==r['node']
      and intent['stdinSeedPath'] is None and intent['privateBytesRecorded'] is False,'observer native launch intent differs')
 prefix=command_prefix(c,cfg,r['node']);need(r['argv'][:len(prefix)]==prefix,'observer actual profile/RPC prefix differs')
 tail=r['argv'][len(prefix):];need(all(isinstance(x,str) for x in tail),'observer args must be exact strings')
 if r['role']=='mine-series':
  need(len(tail)==8 and tail[:3]==['mining','mine-paid-series','--manifest']
       and tail[4]=='--outbox' and tail[6]=='--checkpoint','unknown mining observer options')
  anchor=tail[7].split(':');need(len(anchor)==2 and re.fullmatch('[0-9]+',anchor[0])
   and re.fullmatch('[0-9a-f]{128}',anchor[1]) and str(int(anchor[0]))==anchor[0]
   and int(anchor[0])<=r['source']['daa'],'invalid retained native mining checkpoint')
  command_checkpoint={'block':anchor[1],'daa':int(anchor[0])}
  required={'--manifest':tail[3],'--outbox':tail[5]}
 else:
  need(len(tail)==10 and tail[:3]==['mining','follow-paid-claim','--assignment']
       and tail[4]=='--request' and tail[6]=='--output-packet' and tail[8]=='--watch-until-daa'
       and re.fullmatch('[0-9a-f]{128}',tail[3]) and tail[9].isdigit() and int(tail[9])>r['source']['daa'],
       'unknown or expired claim observer options')
  required={'--request':tail[5],'--output-packet':tail[7]};command_checkpoint=None
 need(scope['paths']==required and len(scope['publicSources'])==1,'observer public authority/output scope differs')
 public=checked(scope['publicSources'][0]);need(str(public)==required.get('--manifest',required.get('--request')),'observer public authority changed')
 for path in required.values():within(path,root,path==str(public))
 within(r['log'],root,True)
 need(all(r['source'][k]==c['observed']['checkpoint'][k] for k in ('genesis','params','schedule')),
      'observer was created under another native network identity')
 actual=process_record(c,r['pid'])
 if actual is not None:
  need(actual['argv']==r['argv'] and actual['pgid']==r['pid'],'observer argv/session differs')
  born=actual['startUnixSeconds']
  need(Path(r['intent']['path']).stat().st_mtime-2<=born<=receipt_path.stat().st_mtime+2,
       'observer PID was reused outside its actual immutable launch interval')
 return {'receipt':receipt_ref,'scope':r['scope'],'command':scope['command'],'intent':r['intent'],'publicSources':scope['publicSources'],
  'role':r['role'],'node':r['node'],'pid':r['pid'],'source':r['source'],'commandCheckpoint':command_checkpoint,
  'paths':required,'actualProcess':actual}
def selected_sources(c,rows):
 points={}
 for row in rows:
  source={k:row['source'][k] for k in ('block','blue','daa')}
  for point in (source,row['commandCheckpoint']):
   if point is None:continue
   old=points.get(point['block'])
   if old is not None:
    need(old['daa']==point['daa'] and ('blue' not in old or 'blue' not in point or old['blue']==point['blue']),
         'same observer anchor has conflicting clocks')
    points[point['block']]={**old,**point}
   else:points[point['block']]=point
 reports=[]
 for n in range(1,5):
  with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
   dag=c['audit'].request(peer,'getBlockDagInfo');head=c['audit'].request(peer,'getBlock',{'hash':dag['sink'],'includeTransactions':False})['block']
   need(head['header']['hash']==dag['sink'] and head['verboseData']['isChainBlock'],'observer current source unavailable')
   proofs=[]
   for point in points.values():
    block=c['audit'].request(peer,'getBlock',{'hash':point['block'],'includeTransactions':False})['block'];header=block['header']
    need(header['hash']==point['block'] and block['verboseData']['isChainBlock']
         and header['daaScore']==point['daa'] and header['blueScore']<=head['header']['blueScore']
         and ('blue' not in point or header['blueScore']==point['blue']),
         'observer launch source or retained checkpoint is not exact selected ancestry')
    proofs.append({'expected':point,'block':block})
   need(c['audit'].request(peer,'getBlockDagInfo')==dag,'observer ancestry source moved')
   reports.append({'node':n,'sink':dag['sink'],'sources':proofs})
 need(all((r['sink'],r['sources'])==(reports[0]['sink'],reports[0]['sources']) for r in reports),
      'four observer ancestry/clock proofs differ')
 return reports

def same_process(expected,actual):
 if actual is None:return
 need(expected is not None,'a previously finished observer PID was reused')
 value=copy.deepcopy(expected);need(actual['ppid'] in (expected['ppid'],1),'observer parent changed unexpectedly')
 value['ppid']=actual['ppid'];need(value==actual,'scoped observer PID/start/argv/env/cwd/executable changed')
def validate_scope(c,item):
 value=load(checked(item));need(value['schema']=='same-claim-native-observer-pacing-scope-v1'
  and value['helper']==ref(Path(__file__).resolve()) and value['runtimeHelper']=={'path':str(OWNER),'sha256':OWNER_SHA}
  and value['runtimeContext']==c['contextRef'] and value['candidate']==c['candidate']
  and value['grantsPacketOrPermitAuthority'] is False and value['privateKeyReads']==value['signatures']==value['submissions']==0,
  'unrecognized native observer pacing scope')
 roles=[];ids=[];active={}
 for row in value['observers']:
  current=receipt_scope(c,row['receipt'],value['seriesConfig'])
  need({k:v for k,v in current.items() if k!='actualProcess'}=={k:v for k,v in row.items() if k!='actualProcess'},
       'retained native observer authority changed')
  same_process(row['actualProcess'],current['actualProcess']);roles.append(row['role']);ids.append(row['pid'])
  if current['actualProcess'] is not None:active[row['pid']]=current['actualProcess']
 need(1<=len(ids)<=6 and len(ids)==len(set(ids)) and len(roles)==len(set(roles)),'observer role/PID repeated')
 return value,active
def scan_with_scope(c,item):
 value,allowed=validate_scope(c,item);d=c['driver']
 c['recovery'].no_controller();ancestry=selected_sources(c,value['observers']);blocked=[]
 for raw in subprocess.check_output(['ps','-axo','pid=,stat=,comm=,command='],text=True).splitlines():
  fields=raw.strip().split(maxsplit=3)
  if len(fields)!=4 or fields[1].startswith('Z'):continue
  pid=int(fields[0])
  if pid==os.getpid():continue
  comm=Path(fields[2]).name
  try:argv=shlex.split(fields[3])
  except ValueError:continue
  if pid in allowed:
   need(comm=='misaka' and argv==allowed[pid]['argv'],'allowed observer row does not match the actual native process')
   continue
  names={Path(a).name for a in argv};hits=sorted(names&d.OPERATOR_SCRIPTS)
  if comm in d.COMPILERS or hits or names&d.CLI_OPERATIONS or comm=='misaka' or str(d.BASE/'independent-build-review-20261209T115631Z/runner.py') in argv:
   blocked.append({'pid':pid,'comm':comm,'operatorNames':hits,'compiler':comm in d.COMPILERS})
 need(not blocked,'unscoped operator remains: '+json.dumps(blocked))
 return {'activeObserverPids':sorted(allowed),'scope':item,'nativeSourceAncestry':ancestry,'ordinaryGlobalScanUnchanged':True}
def scoped_driver(c,item):
 validate_scope(c,item);view=types.SimpleNamespace(**vars(c['driver']))
 def scan(recovery):
  need(recovery is c['recovery'],'observer scope used with another runtime')
  return scan_with_scope(c,item)
 view.scan_operators=scan
 return view
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--runtime-context',type=Path,required=True);p.add_argument('--runtime-context-sha256',required=True)
 p.add_argument('--series-config',type=Path,required=True);p.add_argument('--series-config-sha256',required=True)
 p.add_argument('--receipts',type=Path,required=True);p.add_argument('--receipts-sha256',required=True);p.add_argument('--out',type=Path,required=True)
 a=p.parse_args();os.umask(0o077);need(__debug__ and sys.platform=='darwin','authorized unoptimized Mac required')
 owner=module();runtime={'path':str(a.runtime_context),'sha256':a.runtime_context_sha256};c=owner.current_context(runtime)
 series={'path':str(a.series_config),'sha256':a.series_config_sha256};list_ref={'path':str(a.receipts),'sha256':a.receipts_sha256}
 receipts=load(checked(list_ref));need(isinstance(receipts,list) and 1<=len(receipts)<=6,'finite exact native observer receipt list required')
 with ExitStack() as locks:
  for path in (owner.REPO/'target/.palw-native-validation.lock',owner.LIVE/'r13-operations/fleet.lock'):
   f=locks.enter_context(path.open('r'));fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
  before=owner.capture(c,require_synced=True)
  rows=[receipt_scope(c,item,series) for item in receipts]
  ancestry=selected_sources(c,rows)
  after=owner.capture(c,require_synced=True)
  need(before['checkpoint']==after['checkpoint'] and before['processes']==after['processes'] and before['clock']==after['clock'],'native source changed during observer review')
  owner.preserve(before['protected'],after['protected'])
  need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==E and not a.out.exists(),'new direct EV output required');a.out.mkdir(mode=0o700)
  item=save(a.out/'observer-scope.json',{'schema':'same-claim-native-observer-pacing-scope-v1','helper':ref(Path(__file__).resolve()),
    'runtimeHelper':{'path':str(OWNER),'sha256':OWNER_SHA},'runtimeContext':runtime,'candidate':c['candidate'],
    'seriesConfig':series,'receiptList':list_ref,'orchestrator':{'path':str(ORCHESTRATOR),'sha256':ORCHESTRATOR_SHA},
    'source':before['checkpoint'],'before':save(a.out/'before.json',before),'after':save(a.out/'after.json',after),
    'nativeSourceAncestry':save(a.out/'source-ancestry.json',ancestry),
    'observers':rows,'grantsPacketOrPermitAuthority':False,'privateKeyReads':0,'signatures':0,'submissions':0,'runtimeOperations':0})
  scan=scan_with_scope(c,item);save(a.out/'review.json',{'status':'PASS','scope':item,'scan':scan,'runtimeOperations':0})
  print(json.dumps({'observerScope':item,'runtimeOperations':0}),flush=True)
if __name__=='__main__':main()
