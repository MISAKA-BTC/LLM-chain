#!/opt/homebrew/bin/python3
"""Successor public process reader. Preserves the original stack/legacy checks;
only PALW_RUNTIME_EVENTS_CONFIG is additionally projected for typed telemetry review.
The original external v2 reader and its old receipt pins remain unchanged."""
from __future__ import annotations
import copy,ctypes,hashlib,importlib.util,json,os,re,subprocess,sys,time,types
from pathlib import Path
E=Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
SHIM=E/'native_stack_exec_v2.py'
SHIM_SHA='e8f58e355505c1cda3853a01cc2445b7ffdb9850b25927b680e5c68b69f23bff'
def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact public reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p and sha(p)==v['sha256'],'changed/noncanonical reference')
 return p
def load(p):return json.loads(Path(p).read_bytes())
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def shim():
 checked({'path':str(SHIM),'sha256':SHIM_SHA})
 s=importlib.util.spec_from_file_location('reviewed_native_stack_exec',SHIM)
 m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def requirements():return shim().requirements()
def prepare(candidate,spec,out):
 need(out.is_absolute() and out.parent==E and out.is_dir() and not out.is_symlink(),'new operation directory required')
 m=shim()
 value={'schema':'same-claim-native-stack-launch-spec-v1','candidate':candidate,
  'nodeBinary':load(checked(candidate))['node'],'launcher':spec['launcher'],'argv':spec['argv'],
  'environment':spec['environment'],'cwd':str(m.REPO),'requirements':m.requirements()}
 m.validate_spec(value)
 item=save(out/'native-stack-spec.json',value);receipt=out/'native-stack-exec.json'
 need(not receipt.exists() and not receipt.is_symlink(),'stack receipt already exists')
 return {'argv':[str(m.SHELL),'-f','-c',m.SHELL_COMMAND,'same-claim-native-stack-preexec',
   spec['argv'][0],'-Bu',str(SHIM),'--spec',item['path'],'--spec-sha256',item['sha256'],'--receipt',str(receipt)],
  'environment':dict(spec['environment']),'cwd':str(m.REPO),'spec':item,'receiptPath':str(receipt),
  'startupRequirements':value['requirements']}
def validate_receipt(item,spec_ref,pid):
 m=shim();v=load(checked(item));spec=m.validate_spec(load(checked(spec_ref)))
 need(v['schema']=='same-claim-native-stack-exec-receipt-v1' and v['status']=='LIMITS_VERIFIED_BEFORE_EXEC'
      and v['helper']=={'path':str(SHIM),'sha256':SHIM_SHA} and v['spec']==spec_ref and v['pid']==pid
      and v['requirements']==spec['requirements'] and v['argv']==spec['argv'] and v['cwd']==spec['cwd'],
      'native stack exec lineage differs')
 need(v['before']==v['after']=={'soft':m.MAIN_LIMIT,'hard':m.MAIN_LIMIT}
      and v['mainLimitsAlreadyAppliedByShell'] is True and v['pythonStackLimitWrites']==0
      and v['limitSetter']==spec['requirements']['shellTransport']
      and v['rustMinStack']==m.RUST_MIN_STACK and v['threadCountsChanged'] is False,
      'native stack limits differ')
 need(v['clockWrites']==v['signatures']==v['submissions']==0,'stack shim operated outside exec scope')
 return spec
def attach(launch,call,child=None):
 path=Path(call['receiptPath']);deadline=time.monotonic()+15
 while not path.exists():
  need(child is not None and child.poll() is None and time.monotonic()<deadline,'stack shim did not produce its exec receipt')
  time.sleep(.05)
 item=ref(path);validate_receipt(item,call['spec'],launch['launcherPid'])
 launch.update(startupRequirements=call['startupRequirements'],stackSpec=call['spec'],stackReceipt=item)
 return launch
def validate_launch(launch):
 need(launch['startupRequirements']==requirements(),'launch startup requirements changed')
 spec=validate_receipt(launch['stackReceipt'],launch['stackSpec'],launch['launcherPid'])
 need(spec['nodeBinary']=={'path':launch['node'],'sha256':launch['nodeSha256']},'stack launch binary differs')
 return spec

def public_environment(raw,driver):
 need(len(raw)>=4 and raw.endswith(b'\0'),'truncated process environment')
 argc=int.from_bytes(raw[:4],sys.byteorder,signed=True);need(0<argc<=len(raw)-4,'invalid process argc')
 end=raw.find(b'\0',4);need(end>=4,'unterminated executable')
 offset=end+1
 while offset<len(raw) and raw[offset]==0:offset+=1
 for _ in range(argc):
  end=raw.find(b'\0',offset);need(end>=offset,'truncated argv');offset=end+1
 values={};allowed=driver.PROTOCOL_ENV|driver.BASE_ENV|{'RUST_MIN_STACK','PALW_RUNTIME_EVENTS_CONFIG'}
 for entry in raw[offset:].split(b'\0'):
  key,sep,value=os.fsdecode(entry).partition('=')
  if not sep or re.fullmatch('[A-Z_][A-Z0-9_]*',key) is None:continue
  if key.startswith(driver.PROTOCOL_PREFIXES):need(key in driver.PROTOCOL_ENV or key=='PALW_RUNTIME_EVENTS_CONFIG','unreviewed protocol environment variable: '+key)
  if key in allowed:
   need(key not in values or values[key]==value,'ambiguous public environment key');values[key]=value
 need(values.get('MISAKA_ISOLATED_RUN_ROOT')==str(driver.FLEET)
      and values.get('PYTHONDONTWRITEBYTECODE')=='1'
      and values.get('RUST_MIN_STACK')=='67108864'
      and 'MISAKA_ISOLATED_RESTART_EVIDENCE' not in values,'reviewed isolated startup environment differs')
 # Actual cohort and topology are checked against the exact authenticated launch,
 # allowing a separately reviewed successor without weakening the legacy branch.
 return values
def process_environment(pid,driver):
 need(sys.platform=='darwin' and type(pid) is int and pid>0,'Darwin process required')
 libc=ctypes.CDLL(None,use_errno=True);mib=(ctypes.c_int*3)(1,49,pid);size=ctypes.c_size_t()
 need(libc.sysctl(mib,3,None,ctypes.byref(size),None,0)==0 and 4<size.value<=16*1024*1024,'cannot size process args')
 buffer=ctypes.create_string_buffer(size.value)
 need(libc.sysctl(mib,3,buffer,ctypes.byref(size),None,0)==0,'cannot read process args')
 return public_environment(buffer.raw[:size.value],driver)
def process_record(driver,pid,binary=None):
 argv=driver.process_command(pid);need(argv is not None,'missing live process')
 mapped=subprocess.check_output(['/usr/sbin/lsof','-nP','-a','-p',str(pid),'-d','txt','-Fn'],text=True).splitlines()
 if binary is not None:need('n'+str(binary) in mapped,'mapped executable differs')
 rows=subprocess.check_output(['/usr/sbin/lsof','-nP','-a','-p',str(pid),'-d','cwd','-Fn'],text=True).splitlines()
 paths=[x[1:] for x in rows if x.startswith('n')];need(len(paths)==1,'ambiguous cwd')
 return dict(pid=pid,argv=argv,cwd=paths[0],environment=process_environment(pid,driver),**driver.process_fields(pid))
def verify_legacy(driver,launch,fleet,topology,old_processes=None,restart_name=None):
 spec=validate_launch(launch);binary=driver.canonical(launch['node'])
 need(sha(binary)==launch['nodeSha256'],'native binary changed');ids=fleet.verify_processes(launch)
 leader=process_record(driver,launch['launcherPid'])
 need(leader['argv']==spec['argv'] and leader['cwd']==spec['cwd']
      and leader['environment']==spec['environment'],'actual launcher differs from stack-verified exec')
 need(spec['launcher']['path']==str(driver.STARTER) and leader['environment'].get('PALW_TEST_COHORT')=='5'
      and leader['environment'].get('MISAKA_LOCAL_DEVNET_NODES')==str(driver.TOPOLOGY),'legacy source fleet identity differs')
 producer=load(driver.FLEET/'evidence/mac-devnet-short-court-rolling-three-source-producer-preflight.json')
 extras=[a for a in producer['argv'] if not a.startswith(('--palw-producer-class=','--palw-class-artifact='))]
 nodes=[]
 for n,pid in enumerate(ids,1):
  row=process_record(driver,pid,binary);need(row['ppid']==leader['pid'],'native node parent differs')
  driver.validate_node_argv(row['argv'],n,binary,[*topology['node'][n-1]['argv'],*(extras if n==1 else [])])
  need(row['environment'].get('PALW_TEST_COHORT')=='5'
       and row['environment'].get('MISAKA_LOCAL_DEVNET_NODES')==str(driver.TOPOLOGY),'legacy node profile env differs')
  row.update(node=n,port=38119+n,mappedExecutable=str(binary),binarySha256=launch['nodeSha256'])
  if old_processes is not None:
   old=old_processes['nodes'][n-1];env=dict(old['environment'])
   env['MISAKA_ISOLATED_RESTART_CHECKPOINT']=restart_name;env['RUST_MIN_STACK']='67108864'
   need(row['argv'][1:]==old['argv'][1:] and row['cwd']==old['cwd'] and row['environment']==env,
        'node changed beyond exact binary/checkpoint/reviewed stack setting')
  nodes.append(row)
 result={'launcher':leader,'nodes':nodes}
 if old_processes is not None:
  driver.validate_pid_transition(old_processes,result);old=old_processes['launcher']
  old_binary=old_processes['nodes'][0]['mappedExecutable'];env=dict(old['environment'])
  env['MISAKA_ISOLATED_RESTART_CHECKPOINT']=restart_name;env['RUST_MIN_STACK']='67108864'
  need(leader['argv']==[str(binary) if a==old_binary else a for a in old['argv']]
       and leader['cwd']==old['cwd'] and leader['environment']==env,'launcher changed beyond reviewed startup requirements')
 return result
def driver_view(driver):
 result=types.SimpleNamespace(**vars(driver))
 result.process_environment=lambda pid:process_environment(pid,driver)
 result.process_record=lambda pid,binary=None:process_record(driver,pid,binary)
 result.verify_processes=lambda launch,fleet,topology,old_processes=None,restart_name=None:verify_legacy(driver,launch,fleet,topology,old_processes,restart_name)
 return result
