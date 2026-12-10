#!/usr/bin/env python3
"""External same-four binary switch, Minimal activation and same-profile reopen.

Preparation only reads public receipts. capture/review/execute are separate
explicit modes for the sole runtime owner. execute never creates jobs, signs,
submits, mines, copies/restores DBs, edits clocks/permits, clears pools/journals,
or falls back to an old configuration. Native startup owns metadata and clock
resume. Ordinary workers keep all retained duties.
"""
from __future__ import annotations
import argparse,copy,hashlib,importlib.util,json,os,re,shutil,signal,stat
import subprocess,sys,time
from contextlib import closing
from pathlib import Path

ROOT=Path('/Users/wata/Downloads/palw-testnet-work')
HERE=ROOT/'rdc-c462-completion-evidence-20261210/pending-autonomous-runtime-activation'
F=ROOT/'mac-devnet-short-court-rolling-three';CLOCK=F/'variable-clock'
REPO=ROOT/'mac-devnet-2b67d21d6';SETTLE=ROOT/'rdc-same-claim-settlement-20261210'
ACTIVATION={'path':str(HERE/'minimal_activation_context_v1.py'),'sha256':'174895cc009076ac17d8351de809ce0031fcc2ab28c66656de88248b16774727'}
DRIVER={'path':str(ROOT/'t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/candidate-transition-prep-20261209T115532Z/switch_gen5_candidate_4a8c8821b579.recovered-prior.DRAFT.py'),'sha256':'4198118d0aad5b74f03a056d66018526be4579e8297b22426813af3ae4fec267'}
STACK_READER={'path':str(Path(__file__).resolve().parent/'native_stack_runtime_v3.py'),'sha256':'6463b1a98925c9dcfa5e629c87d9d6ad7f0dab180cc6789a844c6c70b38bfacc'}
SHELL={'path':'/bin/zsh','sha256':'1948be8739e754fa56e9e774b393d921d35cb634cd16c3f54c34c2873b8c7d7d'}
SHELL_PROBE={'path':str(SETTLE/'stack-limit-shell-exec-probes-01.json'),'sha256':'ea898f663e0a74f87ed365d518099822059fb2955756dcb4051f5f2f96a36db7'}
PACKET_READER={'path':str(ROOT/'rdc-c462-completion-evidence-20261210/pending-autonomous-runtime-controller/resident_permit_v1.py'),'sha256':'dfe2cb6d973303370ed10227802759e040b2d28f1474d12d5c0f2a9d89e92562'}
LAUNCHER={'path':str(ROOT/'rdc-wip-c462-merge/scripts/drills/isolated-resident-controller/activation/minimal_native_launcher_v2.py'),'sha256':'ce2464e576111e15ebb8331eb8ec9cf6f10197f81fa4df2434a918fc820aff20'}
MAIN_STACK=67092480;THREAD_STACK=67108864;DISK_FLOOR=24719239750
SHELL_TEXT='ulimit -S -s 65520 || exit 77\nexec "$@"'
MODES={'qualified-binary-switch','minimal-activation','minimal-same-profile-reopen','minimal-finite-worker-install'}
EMPTY_SHA=hashlib.sha256(b'').hexdigest()
STARTUP_LINE=re.compile(r'\[private-native-startup\] accepted tip=([0-9a-f]{128}) DAA=(\d+) import_epoch=(\d+) state=([0-9a-f]{128}) clock_floor_ms=(\d+)')
CLOCK_START=re.compile(rb'\[test-clock\] isolated simulated wall clock starts at (\d+);')
CLOCK_ACK=re.compile(rb'\[private-historical-clock\] requested_ms=(\d+) observed_ms=(\d+)')
JOB_TEMPLATE_NAME='resident-job-template-v2.borsh'
JOB_TEMPLATE_TARGET=F/'node-1/journal'/JOB_TEMPLATE_NAME
PUBLIC_CONFIG_LIMIT=4*1024*1024
NATIVE_INSPECTION_LIMIT=16*1024*1024

def need(ok,why):
    if not ok:raise RuntimeError(why)
def digest(p):
    h=hashlib.sha256()
    with Path(p).open('rb') as f:
        for block in iter(lambda:f.read(1048576),b''):h.update(block)
    return h.hexdigest()
def reference(p):return {'path':str(Path(p).resolve(strict=True)),'sha256':digest(p)}
def api():
    p=Path(ACTIVATION['path']);need(digest(p)==ACTIVATION['sha256'],'activation reader changed')
    spec=importlib.util.spec_from_file_location('minimal_activation_pinned',p)
    m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def read(item):return api().read(item)
def checked(item):return api().checked(item)
def module(item,name):return api().module(item,name)
def output_dir(path):
    p=Path(path);need(p.is_absolute() and p.parent.resolve(strict=True)==HERE and not p.exists() and not p.is_symlink(),'fresh direct evidence operation directory required')
    p.mkdir(mode=0o700);return p
def save(path,value):
    p=Path(path);need(p.is_absolute() and p.parent.resolve(strict=True).is_relative_to(HERE) and not p.exists() and not p.is_symlink(),'new canonical runtime evidence required')
    with p.open('x') as f:json.dump(value,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
    return reference(p)
def save_bytes(path,value):
    p=Path(path);need(p.is_absolute() and p.parent.resolve(strict=True).is_relative_to(HERE) and not p.exists() and not p.is_symlink(),'new native public evidence required')
    with p.open('xb') as f:f.write(value);f.flush();os.fsync(f.fileno())
    return reference(p)
def same_ref(a,b):checked(a);checked(b);need(a==b,'pinned reference differs')
def integer(x):return type(x) is int and 0<=x<2**64-1
def disk_guard():need(shutil.disk_usage(F).free>=DISK_FLOOR,'retained disk floor reached')
def absent(path):need(not Path(path).exists() and not Path(path).is_symlink(),'owned clock permit/floor is not held')
def clock_snapshot(lineage):
    need(lineage['runRoot']==str(CLOCK) and lineage['origin']['path']==str(CLOCK/'origin.json'),'original clock lineage required')
    checked(lineage['origin']);absent(CLOCK/'heartbeat-permit.json');absent(CLOCK/'floor-parent')
    return {'origin':reference(CLOCK/'origin.json'),'command':reference(CLOCK/'clock.json'),'permitAbsent':True,'floorParentAbsent':True}
def status_metadata(v):return {'genesis':v['genesisHash'],'params':v['consensusParamsId'],'schedule':v['consensusScheduleId']}

def validate_topology(item):
    top=read(item);need([r['seat'] for r in top['node']]==[1,2,3,4],'same ordered four nodes required')
    for i,row in enumerate(top['node'],1):
        need(row['ports']=={'p2p':38099+i,'grpc':38109+i,'json':38119+i,'borsh':38129+i,'evm':38139+i},'isolated original ports changed')
        need('--appdir='+str(F/f'node-{i}/db') in row['argv'] and '--outpeers=0' in row['argv'] and '--nodnsseed' in row['argv'],'original same DB/isolation arguments required')
        for flag,port in [('listen',38099+i),('rpclisten',38109+i),('rpclisten-json',38119+i),('rpclisten-borsh',38129+i),('evm-rpc-listen',38139+i)]:
            need('--'+flag+'=127.0.0.1:'+str(port) in row['argv'],'native port/interface changed')
    return top

def protected_snapshot(scopes,retained,replacements=()):
    """Future root execution only: opaque digests, never parse/print custody bytes.
    No caller may broaden the protected scopes beyond its real source receipt.
    """
    want={str(F/f'node-{i}'/k) for i in range(1,5) for k in ('keys','journal')}
    need(want<=set(scopes) and len(scopes)==len(set(scopes)),'same-four custody scopes missing')
    result={}
    for name in sorted(scopes):
        root=Path(name);need(root.is_absolute() and root.is_dir() and not root.is_symlink() and root.resolve()==root and root.is_relative_to(F),'noncanonical protected scope')
        files={}
        for p in sorted(root.rglob('*')):
            need(not p.is_symlink(),'symlink in protected scope')
            if p.is_file():
                st=p.stat();files[str(p.relative_to(root))]={'bytes':st.st_size,'sha256':digest(p),'device':st.st_dev,'inode':st.st_ino,'mode':stat.S_IMODE(st.st_mode)}
        result[name]=files
    fixed={};updated={x['targetPath']:x['newSha256'] for x in replacements}
    for item in retained:
        p=Path(item['path']);need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve()==p,'noncanonical retained input')
        expected=updated.get(str(p),item['sha256']);need(digest(p)==expected,'retained input bytes changed');fixed[str(p)]=expected
    dirs=[]
    for i in range(1,5):
        for k in ('db','journal'):
            p=F/f'node-{i}'/k;st=p.stat()
            need(p.is_dir() and not p.is_symlink() and p.resolve()==p,'same-four directory changed')
            dirs.append({'path':str(p),'device':st.st_dev,'inode':st.st_ino})
    return {'schema':'same-four-minimal-protected-v1','retainedInputs':fixed,'keysAndJournals':result,'directories':dirs}

def compare_protected(before,after,additions=(),replacements=(),journal_delta=None):
    changes={x['targetPath']:x for x in replacements};fixed=dict(before['retainedInputs'])
    journal_delta=journal_delta or {'created':[],'changed':[],'removed':[]}
    need(journal_delta['removed']==[],'native worker cannot remove retained journals')
    generated={x['path']:x for x in journal_delta['created']};diagnostics={x['path']:x for x in journal_delta['changed']}
    need(len(generated)==len(journal_delta['created']) and len(diagnostics)==len(journal_delta['changed']) and not set(generated)&set(diagnostics),'ambiguous native journal delta')
    generated_seen=set();diagnostics_seen=set()
    for path,row in changes.items():
        if path in fixed:fixed[path]=row['newSha256']
        if path==str(JOB_TEMPLATE_TARGET):
            root=str(JOB_TEMPLATE_TARGET.parent);name=JOB_TEMPLATE_NAME
            actual=after['keysAndJournals'][root].get(name)
            need(row['beforeSha256'] is None and name not in before['keysAndJournals'][root]
                 and isinstance(actual,dict) and actual['sha256']==row['newSha256'] and actual['mode']==0o600,
                 'new original JobTemplate must remain in the actual after inventory')
    need(before['directories']==after['directories'] and fixed==after['retainedInputs'],'retained input or directory identity changed')
    need(set(before['keysAndJournals'])==set(after['keysAndJournals']),'custody scope changed')
    allowed=set(additions);seen=set()
    for root,old in before['keysAndJournals'].items():
        new=after['keysAndJournals'][root]
        for name,row in old.items():
            path=str(Path(root)/name)
            if path in changes:
                change=changes[path];need(row['sha256']==change['beforeSha256'] and name in new and new[name]['sha256']==change['newSha256'] and new[name]['mode']==change['mode'],'reviewed public config replacement differs')
            elif path in diagnostics:
                change=diagnostics[path]
                need(Path(root).name=='journal' and name=='fast-cycle-progress.json' and change['before']==row and {k:v for k,v in change.items() if k not in ('path','before','publicCopy')}==new.get(name),'reviewed native diagnostic delta differs')
                diagnostics_seen.add(path)
            else:need(new.get(name)==row,'retained custody/journal bytes or identity changed')
        for name in set(new)-set(old):
            path=str(Path(root)/name);row=new[name]
            if path in changes:
                change=changes[path];need(change['beforeSha256'] is None and row['sha256']==change['newSha256'] and row['mode']==change['mode'],'reviewed new public config differs')
            elif path in generated:
                need(root in {str(F/f'node-{i}/journal') for i in range(1,5)} and {k:v for k,v in generated[path].items() if k!='path'}==row,'reviewed new native journal metadata differs')
                generated_seen.add(path)
            else:
                need(path in allowed and path in {str(F/f'node-{i}/journal/.holder-service.lock') for i in range(1,5)} and row['bytes']==0 and row['sha256']==EMPTY_SHA and row['mode']==0o600,'undeclared protected addition')
                seen.add(path)
    need(seen==allowed,'declared protected addition differs from actual delta')
    need(generated_seen==set(generated) and diagnostics_seen==set(diagnostics),'declared native journal delta differs from actual inventory')


# Public occurrence telemetry is an observation input, never native authority.
TELEMETRY_ENV='PALW_RUNTIME_EVENTS_CONFIG'
TELEMETRY_CONFIG_BYTES=16384
TELEMETRY_LOG_BYTES=8*1024*1024
TELEMETRY_ROW_BYTES=32768

def _telemetry_object(pairs):
    value={}
    for key,item in pairs:
        need(key not in value,'duplicate telemetry JSON key')
        value[key]=item
    return value

def _telemetry_read_public(path,limit,*,identity=None,exact_bytes=None,first_line=False):
    """Bind bounded bytes to one regular FD; append is allowed, replacement/short read is not."""
    need(path.is_absolute() and path.resolve(strict=True)==path,'canonical telemetry path required')
    before=path.lstat()
    need(stat.S_ISREG(before.st_mode),'regular telemetry file required')
    expected=(before.st_dev,before.st_ino)
    need(identity is None or expected==identity,'telemetry public file identity differs')
    fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    with os.fdopen(fd,'rb') as stream:
        opened=os.fstat(stream.fileno())
        need(stat.S_ISREG(opened.st_mode) and (opened.st_dev,opened.st_ino)==expected,
             'telemetry public file was replaced before open')
        amount=min(opened.st_size,limit) if exact_bytes is None else exact_bytes
        need(type(amount) is int and 0<=amount<=min(opened.st_size,limit),'bounded saved telemetry prefix required')
        raw=stream.readline(limit+1) if first_line else stream.read(amount)
        need(first_line or len(raw)==amount,'short telemetry prefix read')
        after=os.fstat(stream.fileno());current=path.lstat()
        need(stat.S_ISREG(current.st_mode) and path.resolve(strict=True)==path
             and (after.st_dev,after.st_ino)==expected==(current.st_dev,current.st_ino)
             and after.st_size>=opened.st_size and current.st_size>=opened.st_size,
             'telemetry public file changed identity or was truncated while read')
    return raw,opened,after

def validate_telemetry_configs(refs,nodes,source_commit):
    need(isinstance(refs,list) and len(refs)==4 and all(isinstance(r,dict) for r in refs)
         and [r.get('node') for r in refs]==[1,2,3,4],
         'telemetry requires exact ordered four public config refs')
    need(isinstance(nodes,list) and len(nodes)==4 and all(isinstance(n,dict) for n in nodes)
         and [n.get('node') for n in nodes]==[1,2,3,4],
         'telemetry requires exact four native nodes')
    need(isinstance(source_commit,str) and re.fullmatch('[0-9a-f]{40}',source_commit),
         'telemetry needs the qualified source identity')
    paths=set();runs=set();values=[]
    fields={'version','run_id','node_id','output','maximum_bytes','maximum_sessions',
            'source_commit','startup_manifest_sha256','manual_audit_manifest_sha256'}
    for row,node in zip(refs,nodes):
        need(set(row)=={'node','configRef'} and type(row['node']) is int
             and type(node['node']) is int,'exact public telemetry node/ref required')
        item=row['configRef'];path=checked(item)
        need(path.suffix=='.json' and path.is_relative_to(ROOT)
             and not {'db','keys','journal'} & set(path.parts),
             'telemetry configuration must be public JSON outside custody/DB')
        raw,before,after=_telemetry_read_public(path,TELEMETRY_CONFIG_BYTES)
        need(before.st_size<=TELEMETRY_CONFIG_BYTES and len(raw)==before.st_size
             and hashlib.sha256(raw).hexdigest()==item['sha256']
             and (before.st_size,before.st_mtime_ns)==(after.st_size,after.st_mtime_ns),
             'telemetry configuration changed while read or exceeds its bound')
        cfg=json.loads(raw,object_pairs_hook=_telemetry_object)
        need(isinstance(cfg,dict) and set(cfg)==fields and type(cfg['version']) is int and cfg['version']==1,
             'exact observation-only telemetry Settings required')
        label=lambda x:isinstance(x,str) and re.fullmatch('[A-Za-z0-9._-]{1,128}',x) is not None
        need(label(cfg['run_id']) and cfg['node_id']==f"node-{row['node']}",
             'telemetry run/node identity differs')
        need(type(cfg['maximum_bytes']) is int and 65536<=cfg['maximum_bytes']<=1<<30
             and type(cfg['maximum_sessions']) is int and 1<=cfg['maximum_sessions']<=1024,
             'telemetry file/session bounds differ from native Settings')
        need(cfg['source_commit'] in (None,source_commit),'telemetry declared source differs from qualified source')
        for name in ('startup_manifest_sha256','manual_audit_manifest_sha256'):
            need(cfg[name] is None or (isinstance(cfg[name],str) and re.fullmatch('[0-9a-f]{64}',cfg[name])),
                 'telemetry audit reference must be a public digest or null')
        need(isinstance(cfg['output'],str),'telemetry output prefix must be public absolute path')
        output=Path(cfg['output'])
        need(output.is_absolute() and output.parent.is_dir() and output.parent.resolve()==output.parent
             and output.is_relative_to(ROOT) and not output.is_relative_to(F)
             and not {'db','keys','journal'} & set(output.parts) and label(output.name)
             and len(f"{output.name}.{cfg['run_id']}.{cfg['node_id']}.4294967295-{'0'*32}.jsonl")<=240,
             'telemetry prefix must stay in a canonical dedicated public run directory')
        need(not output.exists() and not output.is_symlink(),'telemetry prefix cannot overwrite an existing path')
        need(str(path) not in paths and isinstance(node.get('environment'),dict)
             and node['environment'].get(TELEMETRY_ENV)==str(path),
             'telemetry env must name its own exact unique config ref')
        paths.add(str(path));runs.add(cfg['run_id'])
        values.append({'node':row['node'],'configRef':item,'settings':cfg,
                       'protocolAuthority':False,'experimentStarted':False,'coverageEstablished':False})
    # Recheck after all four reads, so a late change to node 1 cannot escape the set.
    need(len(runs)==1,'all four telemetry configs must name the same observation run')
    for row in refs:checked(row['configRef'])
    return values

def telemetry_startup_readback(refs,processes,logs,source_commit,prior=None):
    """Reuse exact launcher stderr bindings. Configured does not imply events or coverage.
    A saved readback is reproduced from its bounded prefix, never from the later log tail.
    """
    configs=validate_telemetry_configs(refs,processes['nodes'],source_commit)
    need(isinstance(logs,list) and all(isinstance(x,dict) for x in logs)
         and [x.get('seat') for x in logs]==[1,2,3,4],'telemetry needs the normal four stderr bindings')
    if prior is not None:
        need(prior.get('schema')=='same-four-telemetry-startup-readback-v1'
             and [x.get('node') for x in prior.get('nodes',[])]==[1,2,3,4],
             'exact saved telemetry readback required')
    results=[]
    diagnostic_fields={'schema','state','error_kind','pid','observer_session_id','run_id','node_id',
                       'output_basename','experiment_started','coverage_complete'}
    for index,(cfg,node,log) in enumerate(zip(configs,processes['nodes'],logs)):
        need(type(log['pid']) is int and log['pid']==node['pid'] and log['startOffset']==0
             and log['processStart']==' '.join(node['started'].split()),
             'telemetry stderr must belong to exact actual startup process')
        path=Path(log['logPath'])
        saved=None if prior is None else prior['nodes'][index]
        raw,st,_=_telemetry_read_public(path,TELEMETRY_LOG_BYTES,identity=(log['device'],log['inode']),
            exact_bytes=None if saved is None else saved['stderrPrefixBytes'])
        amount=len(raw);prefix_sha=hashlib.sha256(raw).hexdigest()
        if saved is not None:need(prefix_sha==saved['stderrPrefixSha256'],'saved telemetry stderr prefix changed')
        records=[];header_refs=[];state='CONFIGURED_ONLY'
        complete=raw[:raw.rfind(b'\n')+1] if raw else b''
        for line in complete.splitlines():
            prefix=b'PALW_RUNTIME_TELEMETRY_STATUS '
            if not line.startswith(prefix):continue
            need(len(line)<=TELEMETRY_ROW_BYTES,'bounded public telemetry diagnostic required')
            value=json.loads(line[len(prefix):],object_pairs_hook=_telemetry_object)
            need(isinstance(value,dict) and set(value)==diagnostic_fields
                 and value['schema']=='palw-runtime-events-status-v1'
                 and type(value['pid']) is int and value['pid']==node['pid']
                 and isinstance(value['state'],str) and re.fullmatch('[a-z_]{1,64}',value['state'])
                 and (value['error_kind'] is None or (isinstance(value['error_kind'],str) and len(value['error_kind'])<=128))
                 and all(value[k] is None or (isinstance(value[k],str) and len(value[k])<=240)
                         for k in ('observer_session_id','run_id','node_id','output_basename'))
                 and value['experiment_started'] is False and value['coverage_complete'] is False,
                 'telemetry diagnostic has another owner or claims native/window authority')
            status=value['state']
            if status=='active_session_started':
                settings=cfg['settings'];session=value['observer_session_id']
                need(isinstance(session,str) and re.fullmatch(str(node['pid'])+'-[0-9a-f]{32}',session)
                     and value['run_id']==settings['run_id'] and value['node_id']==settings['node_id'],
                     'telemetry startup session differs from exact process/run/node')
                expected=f"{Path(settings['output']).name}.{settings['run_id']}.{settings['node_id']}.{session}.jsonl"
                need(value['output_basename']==expected,'telemetry session output differs from exact prefix')
                event_path=Path(settings['output']).parent/expected
                header_raw,st0,_=_telemetry_read_public(event_path,TELEMETRY_ROW_BYTES,first_line=True)
                need(len(header_raw)<=TELEMETRY_ROW_BYTES and header_raw.endswith(b'\n'),
                     'complete bounded telemetry session header required')
                header=json.loads(header_raw,object_pairs_hook=_telemetry_object)
                need(isinstance(header,dict) and header.get('schema')=='palw-runtime-events-v1'
                     and header.get('kind')=='telemetry_session_started'
                     and header.get('run_id')==settings['run_id'] and header.get('node_id')==settings['node_id']
                     and header.get('process_id')==node['pid'] and header.get('observer_session_id')==session
                     and header.get('output_basename')==expected
                     and header.get('source_build_sha256')==node['binarySha256']
                     and header.get('config_sha256')==cfg['configRef']['sha256']
                     and header.get('experiment_window_authority') is False and header.get('native_ms') is None
                     and header.get('native_acceptance_block') is None and header.get('selected_state') is None
                     and header.get('coverage_complete') is False,'telemetry header does not bind actual startup/config/binary')
                header_refs.append({'path':str(event_path),'device':st0.st_dev,'inode':st0.st_ino,
                    'headerBytes':len(header_raw),'headerSha256':hashlib.sha256(header_raw).hexdigest(),
                    'observerSessionId':session})
                if state=='CONFIGURED_ONLY':state='SESSION_HEADER_BOUND'
            else:
                # Optional observation failure must not become native protocol authority.
                state='TELEMETRY_INCOMPLETE'
            records.append(value)
        results.append({'node':node['node'],'pid':node['pid'],'configRef':cfg['configRef'],'status':state,
            'stderrBinding':log,'stderrPrefixBytes':amount,'stderrPrefixSha256':prefix_sha,
            'stderrPrefixIsWholeFileAtCapture':amount==st.st_size if saved is None else saved['stderrPrefixIsWholeFileAtCapture'],
            'sessionHeaders':header_refs,'diagnostics':records,'experimentStarted':False,'coverageEstablished':False})
    for row in refs:checked(row['configRef'])
    value={'schema':'same-four-telemetry-startup-readback-v1','nodes':results,
           'nativeAuthority':False,'experimentStarted':False,'coverageEstablished':False,
           'fullWindowStderrAuditRequired':True}
    if prior is not None:need(value==prior,'telemetry readback differs from exact retained startup evidence')
    return value

def process_tools():return module(DRIVER,'minimal_reused_process_primitives'),module(STACK_READER,'minimal_reused_public_environment')
def process_set(expected,binary,topology):
    driver,stack=process_tools();checked(binary);validate_topology(topology)
    leader=stack.process_record(driver,expected['launcher']['pid'])
    expected_leader=copy.deepcopy(expected['launcher'])
    need(leader['ppid'] in (expected_leader['ppid'],1),'launcher changed owner')
    expected_leader['ppid']=leader['ppid'];need(leader==expected_leader,'actual launcher identity changed')
    rows=[]
    need([x['node'] for x in expected['nodes']]==[1,2,3,4],'four exact native process identities required')
    for n,old in enumerate(expected['nodes'],1):
        r=stack.process_record(driver,old['pid'],Path(binary['path']))
        r.update(node=n,port=38119+n,mappedExecutable=binary['path'],binarySha256=binary['sha256'])
        need(r==old and r['ppid']==leader['pid'],'actual native process changed')
        found=subprocess.run(['/usr/sbin/lsof','-nP','-sTCP:LISTEN','-t',f'-iTCP:{38119+n}'],capture_output=True,text=True)
        need(found.returncode==0 and set(found.stdout.split())=={str(r['pid'])},'native RPC listener ownership changed')
        rows.append(r)
    need(len({leader['pid'],*[r['pid'] for r in rows]})==5,'unique owner and four children required')
    return {'launcher':leader,'nodes':rows}

def observe_four(*,require_minimal=False,ancestry=None):
    rpc=module(api().RPC_HELPER,'minimal_runtime_wrpc');reports=[]
    for n in range(1,5):
        with closing(rpc.WsRpc(port=38119+n,timeout=30)) as peer:
            dag=peer.call('getBlockDagInfo');info=peer.call('getInfo');status=peer.call('getPalwNodeStatus')
            need(info['isSynced'] is True and status['pruningImportStable'] and status['importSessionAvailable'] and status['importSessionPhase'] in ('idle','legacy-stable'),'native runtime not synchronized/stable')
            block=peer.call('getBlock',{'hash':dag['sink'],'includeTransactions':False})['block']
            need(block['header']['hash']==dag['sink'] and block['verboseData']['isChainBlock'] and not block['verboseData']['isHeaderOnly'],'actual native accepted source missing')
            peers=peer.call('getConnectedPeerInfo')['peerInfo']
            need(peers and all(p['address']['ip']=='127.0.0.1' and not p['is_ibd_peer'] for p in peers),'isolated four-peer connectivity differs')
            envelope=peer.call('getPalwFenceSchedule',{'view':'minimal-resident-state-v1','key':dag['sink']})
            view=api().decode(envelope['viewJson']) if envelope.get('available') and envelope.get('found') else None
            if require_minimal:need(view is not None,'new native Minimal observation unavailable')
            if view is not None:
                need(view['readOnly'] is True and api().point(view)=={'block':dag['sink'],'blue':block['header']['blueScore'],'daa':block['header']['daaScore']} and api().meta(view)==status_metadata(status),'native post-state owner differs')
            pool=peer.call('getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})['mempoolEntries']
            history=None
            if ancestry is not None:
                old=peer.call('getBlock',{'hash':ancestry,'includeTransactions':False})['block']
                need(old['header']['hash']==ancestry and old['verboseData']['isChainBlock'],'native adoption proof left selected lineage')
                history=peer.call('getVirtualChainFromBlock',{'startHash':ancestry,'includeAcceptedTransactionIds':False})
                need(not history['removedChainBlockHashes'],'native adoption lineage removed')
            need(peer.call('getBlockDagInfo')==dag,'native source drift during capture')
            reports.append({'node':n,'peerId':info['p2pId'],'isSynced':True,'metadata':status_metadata(status),
                'checkpoint':{'block':dag['sink'],'blue':block['header']['blueScore'],'daa':block['header']['daaScore']},
                'block':block,'nativeView':view,'mempoolEntries':pool,'history':history,
                'importEpoch':status.get('importSessionEpoch'),'peers':peers})
    need(len({r['peerId'] for r in reports})==4,'four independent native peer identities required')
    for field in ('metadata','checkpoint','block','mempoolEntries','history'):
        need(all(x[field]==reports[0][field] for x in reports),'native four-peer '+field+' differs')
    views=[x['nativeView'] for x in reports]
    if views[0] is not None:
        for key in ('genesis','consensusParamsId','consensusScheduleId','selectedBlock','selectedBlue','selectedDaa','nativePostStateRoot','configuredMinimalActivation','nativeMinimalActivation','rateClockElapsedMs','rateClockAbsoluteMs'):
            need(all(v is not None and v[key]==views[0][key] for v in views),'native Minimal '+key+' differs')
    else:need(all(v is None for v in views),'mixed old/new native observations')
    return {'schema':'same-four-minimal-native-capture-v1','checkpoint':reports[0]['checkpoint'],'metadata':reports[0]['metadata'],'reports':reports,'readOnly':True}

def validate_capture(v):
    need(v['schema']=='same-four-minimal-native-capture-v1' and v['readOnly'] is True and [r['node'] for r in v['reports']]==[1,2,3,4] and len({r['peerId'] for r in v['reports']})==4,'actual same-four native capture required')
    for row in v['reports']:
        b=row['block'];need(row['isSynced'] is True and row['checkpoint']==v['checkpoint'] and row['metadata']==v['metadata'] and b['header']['hash']==v['checkpoint']['block'] and b['verboseData']['isChainBlock'] and not b['verboseData']['isHeaderOnly'],'native capture point differs')
        if row['nativeView'] is not None:need(api().point(row['nativeView'])==v['checkpoint'] and api().meta(row['nativeView'])==v['metadata'],'native view metadata differs')
    for field in ('block','mempoolEntries','history'):
        need(all(x[field]==v['reports'][0][field] for x in v['reports']),'recorded four-peer '+field+' differs')
    return v

def validate_held(snapshot,expected=None):
    validate_capture(snapshot)
    need(all(r['mempoolEntries']==[] for r in snapshot['reports']),'current mempool conflicts with finite held restart; do not clear or suppress workers')
    if expected is not None:need(snapshot['checkpoint']==expected,'held parent changed')
    return snapshot

def validate_source_plan(item):
    p=read(item)
    need(set(p)=={'schema','ownerHandoff','priorOperation','priorLaunch','priorCapture','runtimeContext','nodeBinary','cliBinary','topology','protectedScopes','retainedInputs','clockLineage','publicationReview'} and p['schema']=='same-four-minimal-source-capture-plan-v1','exact source capture plan required')
    for key in ('ownerHandoff','priorOperation','priorLaunch','priorCapture','nodeBinary','cliBinary','publicationReview'):checked(p[key])
    h=read(p['ownerHandoff']);need(h['schema']=='same-four-minimal-runtime-owner-handoff-v1' and h['soleRuntimeOperator'] is True and h['priorOperation']==p['priorOperation'] and h['priorLaunch']==p['priorLaunch'],'actual sole runtime owner handoff required')
    prior=read(p['priorCapture']);need(prior['launch']==read(p['priorLaunch']) and set(p['protectedScopes'])==set(prior['protected']),'source capture must retain actual prior launch/protected scopes')
    validate_topology(p['topology']);return p

def check_local_packets(processes,native):
    paths=sorted({r['environment']['MISAKA_HEARTBEAT_MAD2_PACKET'] for r in processes['nodes'] if 'MISAKA_HEARTBEAT_MAD2_PACKET' in r['environment']})
    producer=[r for r in processes['nodes'] if any(x=='--palw-produce' or x.startswith('--palw-produce=') for x in r['argv'])]
    need(len(producer)==1 and producer[0]['node']==1,'actual sole isolated producer required')
    addresses=[x.split('=',1)[1] for x in producer[0]['argv'] if x.startswith('--palw-heartbeat-miner-address=')]
    need(len(addresses)==1,'actual native heartbeat pay address required')
    rpc=module(api().RPC_HELPER,'minimal_publication_template_rpc');daas=[]
    for n in range(1,5):
        with closing(rpc.WsRpc(port=38119+n,timeout=10)) as peer:
            template=peer.call('getBlockTemplate',{'payAddress':addresses[0],'extraData':[]})['block']
            need(template['header']['parentsByLevel'][0]==[native['checkpoint']['block']] and peer.call('getBlockDagInfo')['sink']==native['checkpoint']['block'],'publication check moved off the actual parent')
            daas.append(template['header']['daaScore'])
    need(len(set(daas))==1 and integer(daas[0]),'native next template DAA differs')
    packet=module(PACKET_READER,'minimal_existing_packet_conflict');records=[]
    for path in paths:
        need(Path(path).parent.resolve(strict=True)==Path(path).parent,'noncanonical actual packet directory')
        value,item=packet.read_public_packet(path)
        need(not packet.bootstrap_packet_conflict(value,native['checkpoint']['block'],daas[0]),'current unexpired publication conflicts with native restart; hold without clearing or suppressing its worker')
        records.append({'path':path,'observed':item,'currentConflict':False})
    return {'paths':paths,'packets':records,'nativeTemplateDaa':daas[0]}

def capture_source(item,out):
    p=validate_source_plan(item);old=read(p['priorCapture'])
    proc=process_set(old['processes'],p['nodeBinary'],p['topology'])
    context=None if p['runtimeContext'] is None else load_runtime_context(p['runtimeContext'])
    native=validate_held(observe_four(require_minimal=context is not None,ancestry=None if context is None else context['proofChild']['block']))
    oldpoint={k:old['checkpoint'][k] for k in ('block','blue','daa')}
    if context is None:need(native['checkpoint']==oldpoint,'historical legacy source capture is no longer current; recapture through its actual owner')
    else:
        for k in ('nodeBinary','cliBinary','topology'):need(p[k]==context[k],'actual adopted source changed identity')
        need(native['metadata']==context['metadataAfter'] and all(r['nativeView']['configuredMinimalActivation']==r['nativeView']['nativeMinimalActivation']==context['activationId'] for r in native['reports']),'actual native adoption/profile differs')
    actualpoint=native['checkpoint']
    publication=read(p['publicationReview'])
    paths=sorted({x['environment']['MISAKA_HEARTBEAT_MAD2_PACKET'] for x in proc['nodes'] if 'MISAKA_HEARTBEAT_MAD2_PACKET' in x['environment']})
    need(publication['schema']=='same-four-minimal-immediate-publication-review-v1' and publication['parent']==actualpoint and publication['priorLaunch']==p['priorLaunch'] and publication['localPacketPaths']==paths and publication['immediateConflicts']==[],'current native publication review required')
    packets=check_local_packets(proc,native)
    before=protected_snapshot(p['protectedScopes'],p['retainedInputs']);clock=clock_snapshot(p['clockLineage'])
    need(process_set(proc,p['nodeBinary'],p['topology'])==proc and protected_snapshot(p['protectedScopes'],p['retainedInputs'])==before,'source changed during handoff capture')
    # A new read-only handoff receipt records the actual running state. It does
    # not alter or promote a failed historic switch operation to PASS.
    launch=dict(read(p['priorLaunch']),nodeEnvironments={str(x['node']):x['environment'] for x in proc['nodes']})
    launch_ref=save(out/'launch.json',launch)
    value={'schema':'same-four-minimal-runtime-handoff-v1','status':'PASS','owner':reference(__file__),'sourcePlan':item,
        'priorOperation':p['priorOperation'],'priorLaunch':p['priorLaunch'],'priorCapture':p['priorCapture'],
        'launch':launch_ref,'processProof':save(out/'processes.json',proc),'native':save(out/'native.json',native),
        'protectedEvidence':save(out/'protected.json',before),'clock':clock,'nodeBinary':p['nodeBinary'],'cliBinary':p['cliBinary'],
        'topology':p['topology'],'checkpoint':actualpoint,'metadata':native['metadata'],'localPacketPaths':paths,'packetPreflight':packets,
        'nodeOperations':0,'originalOperationUnmodified':True,'newBlocks':0,'signatures':0,'submissions':0}
    return save(out/'handoff.json',value)

def validate_handoff(item):
    h=read(item);need(h['schema']=='same-four-minimal-runtime-handoff-v1' and h['status']=='PASS' and h['owner']==reference(__file__) and h['nodeOperations']==h['newBlocks']==h['signatures']==h['submissions']==0 and h['originalOperationUnmodified'] is True,'actual read-only handoff receipt required')
    p=validate_source_plan(h['sourcePlan']);need(h['priorOperation']==p['priorOperation'] and h['priorLaunch']==p['priorLaunch'] and h['priorCapture']==p['priorCapture'],'source handoff lineage differs')
    for k in ('nodeBinary','cliBinary','topology'):need(h[k]==p[k],'source identity changed')
    validate_held(read(h['native']),h['checkpoint']);return h

def prepare_activation_preflight(handoff_ref,out):
    h=validate_handoff(handoff_ref);native=read(h['native'])
    publication=save(out/'publication-review.json',{'schema':'same-four-minimal-immediate-publication-review-v1',
        'parent':h['checkpoint'],'priorLaunch':h['launch'],'localPacketPaths':h['localPacketPaths'],
        'immediateConflicts':[],'sourceHandoff':handoff_ref,'actualPacketPreflight':h['packetPreflight']})
    return save(out/'activation-preflight.json',{'schema':'same-four-minimal-migration-preflight-v1','status':'PASS',
        'parent':h['checkpoint'],'metadata':h['metadata'],'immediateConflicts':[],
        'poolCleared':False,'journalCleared':False,'workersSuppressed':False,'oldObligationsRequiredZero':False,
        'nativeEvidence':[h['native'],h['processProof']],'publicationReview':publication,
        'nodes':[{'node':r['node'],'mempoolEntries':r['mempoolEntries']} for r in native['reports']]})

def startup_requirements(item,qualification):
    q=read(qualification);r=read(item)
    need(q['startupRequirements']==item and r['schema']=='same-four-minimal-native-startup-requirements-v1' and r['sourceCommit']==q['sourceCommit'],'new qualified source startup requirements required')
    need(r['mainStackSoftBytes']==r['mainStackHardBytes']==MAIN_STACK and r['rustMinStackBytes']==THREAD_STACK and r['pythonStackLimitWrites']==0 and r['threadCountsChanged'] is False,'retained finite stack requirement differs')
    transport={'shell':SHELL,'arguments':['-f','-c',SHELL_TEXT,'same-four-minimal-native-stack-preexec']}
    need(r['shellTransport']==transport and r['shellProbe']==SHELL_PROBE and r['sourceEvidence'],'actual reviewed native stack transport/source evidence required')
    checked(SHELL);probe=read(SHELL_PROBE)
    rows=[x for x in probe['results'] if x['requestedKiB']==65520]
    need(len(rows)==1 and rows[0]['returncode']==0 and rows[0]['stderr']=='' and api().decode(rows[0]['stdout'])['limits']==[MAIN_STACK,MAIN_STACK],'retained shell stack proof differs')
    for x in r['sourceEvidence']:checked(x)
    return r

def origin_context(item,depth=0):
    need(depth<32,'bounded authentic runtime lineage required')
    v=read(item)
    if v.get('schema')=='same-four-minimal-runtime-context-v1' and v.get('contextKind')=='minimal-activation':
        c=api().load_context(item);op=read(c['operation'])
        c=dict(c,baseContext=item,currentCheckpoint=c['proofChild'],processProof=op['processProof'],
            nativeRuntimeOperation=op['nativeRestartOperation'],clockAcknowledgements=acknowledgements(op['nativeRestartOperation']))
        return c
    need(v.get('schema')=='same-four-minimal-runtime-context-v1' and v.get('contextKind') in ('minimal-same-profile-reopen','minimal-finite-worker-install'),'authentic Minimal context required')
    expected=reopened_context_value(v['restartReview'],v['reopenOperation'],depth+1)
    need(v==expected,'reopened Minimal context differs from actual native operation');return v
def load_runtime_context(item):return origin_context(item)

def review_runtime_plan(item):
    p=read(item)
    need(set(p)=={'schema','kind','sourceHandoff','runtimeContext','qualification','candidate','nodeBinary','cliBinary','topologyBefore','topologyAfter','activationPlan','activationReview','workerStartupReader','workerStartupReview','startupRequirements','maxStartupSeconds','maxStopSeconds','beforeBlue','beforeDaa','boundsEvidence','allowedProtectedAdditions'} and p['schema']=='same-four-minimal-native-runtime-plan-v1' and p['kind'] in MODES,'exact finite runtime plan required')
    h=validate_handoff(p['sourceHandoff']);native=validate_held(read(h['native']),h['checkpoint'])
    before=validate_topology(p['topologyBefore']);after=validate_topology(p['topologyAfter'])
    need(h['topology']==p['topologyBefore'],'actual source topology differs')
    q=read(p['qualification']);need(q['schema']=='same-four-minimal-source-qualification-v1' and q['status']=='PASS' and q['publicDeployment'] is False and re.fullmatch('[0-9a-f]{40}',q['sourceCommit']),'actual isolated final source qualification required')
    for key in ('candidate','nodeBinary','cliBinary'):need(q[key]==p[key],'qualification/binary binding differs');checked(p[key])
    checked(q['gate']);req=startup_requirements(p['startupRequirements'],p['qualification'])
    need(all(type(p[x]) is int and 1<=p[x]<=7200 for x in ('maxStartupSeconds','maxStopSeconds')),'finite startup/shutdown bounds required')
    need(integer(p['beforeBlue']) and integer(p['beforeDaa']) and h['checkpoint']['blue']<p['beforeBlue'] and h['checkpoint']['daa']<p['beforeDaa'] and p['boundsEvidence'],'finite actual held point bounds required')
    for x in p['boundsEvidence']:checked(x)
    additions=p['allowedProtectedAdditions'];need(isinstance(additions,list) and len(additions)==len(set(additions))<=4 and all(x in {str(F/f'node-{i}/journal/.holder-service.lock') for i in range(1,5)} for x in additions),'only explicitly reviewed native empty holder leases may be new')
    context=None;activation=None;meta=native['metadata'];activation_id=None
    if p['kind']=='minimal-activation':
        need(p['runtimeContext'] is None and p['workerStartupReview'] is None and p['workerStartupReader'] is None and not additions,'initial activation cannot install workers or protected additions')
        activation=api().validate_review(p['activationReview']);ap=read(p['activationPlan'])
        need(activation['plan']==p['activationPlan'] and ap['priorOperation']==p['sourceHandoff'] and ap['priorLaunch']==h['launch'] and ap['protectedEvidence']==h['protectedEvidence'],'activation must start from the actual new source handoff')
        for k in ('candidate','qualification','nodeBinary','cliBinary','topologyBefore','topologyAfter'):need(ap[k]==p[k],'activation runtime input differs')
        need(activation['parent']==h['checkpoint'] and activation['metadataBefore']==meta,'native activation predecessor differs')
        need(all(r['nativeView'] is not None and r['nativeView']['nativePostStateRoot']==activation['anchorRoot'] and r['nativeView']['nativeMinimalActivation'] is None for r in native['reports']),'actual native unadopted post-state anchor required; qualify/reopen old profile first if unavailable')
        meta=activation['metadataAfter'];activation_id=activation['activationId']
    elif p['kind']=='qualified-binary-switch':
        need(p['runtimeContext'] is None and p['activationPlan'] is None and p['activationReview'] is None and p['workerStartupReview'] is None and p['workerStartupReader'] is None and before==after,'binary-only switch cannot change protocol/configuration')
        need(all('--minimal-gc2-activation' not in x['argv'] for x in before['node']),'existing Minimal profile requires authentic adopted context')
    else:
        need(p['activationPlan'] is None and p['activationReview'] is None and not additions,'same-profile reopen cannot re-adopt or add custody files')
        context=load_runtime_context(p['runtimeContext'])
        for k in ('candidate','nodeBinary','cliBinary'):need(p[k]==context[k],'same-profile reopen cannot change binary/candidate')
        for k in ('nodeBinary','cliBinary'):need(p[k]==h[k],'actual same-profile source binary differs')
        need(context['metadataAfter']==meta and context['topology']==p['topologyBefore'],'authentic adopted profile differs')
        activation_id=context['activationId']
        need(all(r['nativeView'] is not None and r['nativeView']['configuredMinimalActivation']==r['nativeView']['nativeMinimalActivation']==activation_id for r in native['reports']),'actual native adoption missing')
        need(before==after,'same-profile/finite worker install cannot change protocol topology')
        if p['kind']=='minimal-same-profile-reopen':
            need(p['workerStartupReview'] is None and p['workerStartupReader'] is None,'pure same-profile reopen cannot install worker configuration')
        else:need(p['workerStartupReview'] is not None and p['workerStartupReader'] is not None,'finite worker install requires its distinct typed review')
    processes=read(h['processProof']);nodes=[]
    for i,row in enumerate(processes['nodes'],1):
        oldargv=row['argv'];prefix=[h['nodeBinary']['path'],*before['node'][i-1]['argv']]
        need(oldargv[:len(prefix)]==prefix,'actual native argv is not bound to source topology')
        extra=oldargv[len(prefix):];need(i==1 or not extra,'unreviewed follower arguments')
        env=dict(row['environment']);env['MISAKA_LOCAL_DEVNET_NODES']=p['topologyAfter']['path'];env['RUST_MIN_STACK']=str(THREAD_STACK)
        need(env.get('MISAKA_ISOLATED_RUN_ROOT')==str(F) and env.get('PYTHONDONTWRITEBYTECODE')=='1' and env.get('MISAKA_PAID_DEVNET_CLOCK')==str(CLOCK/'clock.json'),'actual retained isolated environment missing')
        nodes.append({'node':i,'argv':[p['nodeBinary']['path'],*after['node'][i-1]['argv'],*extra],'environment':env,'cwd':row['cwd']})
    worker=None;telemetry=None
    if p['workerStartupReview'] is not None:
        need(p['kind']=='minimal-finite-worker-install' and p['workerStartupReader'] is not None,'worker setup is a separate finite-install preparation')
        owner=module(p['workerStartupReader'],'minimal_reviewed_worker_startup')
        worker=owner.load_worker_startup_review(p['workerStartupReview'])
        need(worker['runtimeContext']==p['runtimeContext'] and worker['topologyBefore']==p['topologyBefore'] and worker['topologyAfter']==p['topologyAfter'] and worker['nodeBinary']==p['nodeBinary'] and worker['sourceCheckpoint']==h['checkpoint'] and worker['sameProtocolIdentity'] is True,'typed worker startup review belongs to another runtime')
        need(worker['schema']=='same-four-minimal-worker-startup-review-v1' and worker['phase'] in ('lease-setup','resident-install'),'unknown native worker startup phase')
        nodes=worker['nodes']
        need([x['node'] for x in nodes]==[1,2,3,4],'exact reviewed four-node worker config required')
        need('telemetryConfigs' in worker or not any(TELEMETRY_ENV in x['environment'] for x in nodes),
             'existing telemetry requires its retained typed config refs')
        if 'telemetryConfigs' in worker:
            telemetry=validate_telemetry_configs(worker['telemetryConfigs'],nodes,q['sourceCommit'])
            need(worker.get('telemetryReview')==telemetry,'typed telemetry review differs')
        producer=worker['producerNode']
        actual_producers=[x['node'] for x in processes['nodes'] if any(a=='--palw-produce' or a.startswith('--palw-produce=') for a in x['argv'])]
        need(producer==1 and actual_producers==[producer],'actual authenticated sole producer differs')
        for row,old in zip(nodes,processes['nodes']):
            need(row['cwd']==old['cwd'] and row['argv']==old['argv'],'finite worker install cannot change native argv')
            diff={k for k in set(row['environment'])|set(old['environment']) if row['environment'].get(k)!=old['environment'].get(k)}
            allowed={'MISAKA_HEARTBEAT_MAD2_PACKET'} if row['node']==producer else set()
            if telemetry is not None:allowed.add(TELEMETRY_ENV)
            need(diff<=allowed,'unreviewed public environment change')
        validate_install_files(worker['files'],read(h['protectedEvidence']),
            job_template=job_template_install_context(read(worker['plan']),context,worker['initialLease']))
        checked(worker['publicConflictReview'])
    launch_env=dict(processes['launcher']['environment']);launch_env['RUST_MIN_STACK']=str(THREAD_STACK);launch_env['MISAKA_LOCAL_DEVNET_NODES']=p['topologyAfter']['path']
    return {'schema':'same-four-minimal-native-runtime-review-v1','owner':reference(__file__),'plan':item,'kind':p['kind'],
        'sourceHandoff':p['sourceHandoff'],'runtimeContext':p['runtimeContext'],'checkpoint':h['checkpoint'],'metadataBefore':native['metadata'],'metadataAfter':meta,
        'activationId':activation_id,'sourceCommit':q['sourceCommit'],'nodeBinary':p['nodeBinary'],'cliBinary':p['cliBinary'],
        'topology':p['topologyAfter'],'nodes':nodes,'launcherEnvironment':launch_env,'startupRequirements':req,
        'workerStartupReview':p['workerStartupReview'],'workerPhase':None if worker is None else worker['phase'],
        'installFiles':[] if worker is None else worker['files'],
        'clockLineage':read(h['sourcePlan'])['clockLineage'],'allowedProtectedAdditions':additions,
        'newBlocksRequested':0,'clockWrites':0,'permitWrites':0,'automaticRollback':False,
        **({'telemetryConfigs':worker['telemetryConfigs'],'telemetryReview':telemetry} if telemetry is not None else {})}

def validate_review(item):
    v=read(item);need(v==review_runtime_plan(v['plan']),'runtime review is not reproducible');return v

def validate_launch_spec(item):
    v=read(item);r=validate_review(v['review']);p=read(r['plan'])
    expected={'schema':'same-four-minimal-native-launch-spec-v1','owner':reference(__file__),'review':v['review'],
        'output':v['output'],'sourceCommit':r['sourceCommit'],'nodeBinary':r['nodeBinary'],'cliBinary':r['cliBinary'],
        'metadata':r['metadataAfter'],'topology':r['topology'],'nodes':r['nodes'],'startupRequirements':r['startupRequirements'],
        'maxStartupSeconds':p['maxStartupSeconds'],'maxStopSeconds':p['maxStopSeconds']}
    need(v==expected and Path(v['output']).parent==HERE and Path(v['output']).is_dir(),'launch spec differs from exact finite review')
    return v

def capture_for_review(r,*,processes=None,binary=None,topology=None,installed=False):
    p=read(r['plan']);h=validate_handoff(r['sourceHandoff']);source=read(h['sourcePlan'])
    proc=process_set(processes or read(h['processProof']),binary or h['nodeBinary'],topology or h['topology'])
    lineage=None if r['runtimeContext'] is None else load_runtime_context(r['runtimeContext'])['proofChild']['block']
    native=observe_four(require_minimal=binary is not None or r['kind']=='minimal-activation',ancestry=lineage)
    need(native['checkpoint']==r['checkpoint'],'held parent changed')
    if not installed:validate_held(native,r['checkpoint'])
    protected=protected_snapshot(source['protectedScopes'],source['retainedInputs'],r['installFiles'] if installed else ());clock=clock_snapshot(source['clockLineage'])
    need(process_set(proc,binary or h['nodeBinary'],topology or h['topology'])==proc,'process identity changed during native capture')
    return {'processes':proc,'native':native,'protected':protected,'clock':clock}

def job_template_install_context(plan,context,initial_lease):
    """Bind only the existing native JobTemplate inspection to a first install.

    The caller has already replayed the typed worker startup/adoption review.
    This does not prepare, sign, decode Borsh, or confer native admission.
    """
    need(isinstance(plan,dict) and isinstance(plan.get('files'),list),'worker plan files required')
    targets=[row for row in plan['files'] if isinstance(row,dict) and row.get('targetPath')==str(JOB_TEMPLATE_TARGET)]
    if not targets:return None
    need(len(targets)==1 and type(targets[0].get('node')) is int and targets[0]['node']==1
         and plan.get('phase')=='resident-install','one producer resident JobTemplate install required')
    inspections=plan.get('inspections')
    need(isinstance(inspections,list) and len(inspections)<=128,'finite native inspection inventory required')
    matches=[row for row in inspections if isinstance(row,dict) and row.get('name')==JOB_TEMPLATE_NAME]
    need(len(matches)==1 and set(matches[0])=={'node','name','receipt'}
         and type(matches[0]['node']) is int and matches[0]['node']==1,'one exact producer JobTemplate inspection required')
    need(isinstance(context,dict) and isinstance(context.get('metadataAfter'),dict),'authenticated Minimal context required')
    scope={'inspection':matches[0]['receipt'],'cliBinary':context.get('cliBinary'),
           'genesis':context['metadataAfter'].get('genesis'),'minimalProfileId':context.get('minimalProfileId'),
           'initialLease':initial_lease}
    need(all(isinstance(scope[key],str) and re.fullmatch('[0-9a-f]{128}',scope[key])
             for key in ('genesis','minimalProfileId','initialLease')),'exact native JobTemplate scope required')
    return scope

def validate_job_template_install(row,source,old,scope):
    need(type(row['node']) is int and row['node']==1 and Path(row['targetPath'])==JOB_TEMPLATE_TARGET
         and row['beforeSha256'] is None and old is None,'JobTemplate is one new producer file; retain an existing original')
    need(source.suffix=='.borsh' and 0<source.stat().st_size<=PUBLIC_CONFIG_LIMIT
         and type(row['mode']) is int and row['mode']==0o600,'bounded exact JobTemplate bytes/mode required')
    need(isinstance(scope,dict) and set(scope)=={'inspection','cliBinary','genesis','minimalProfileId','initialLease'}
         and all(isinstance(scope[key],str) and re.fullmatch('[0-9a-f]{128}',scope[key])
                 for key in ('genesis','minimalProfileId','initialLease')),'native JobTemplate inspection scope required')
    checked(scope['cliBinary']);receipt=checked(scope['inspection'])
    need(receipt.stat().st_size<=NATIVE_INSPECTION_LIMIT,'bounded native inspection receipt required')
    record=read(scope['inspection'])
    need(isinstance(record,dict) and set(record)=={'schema','kind','binary','input','publicKeys','argv','exit','stdout','stderr'}
         and record['schema']=='same-four-native-resident-inspection-v1' and record['kind']=='job-template'
         and record['binary']==scope['cliBinary'] and record['input']==row['sourceRef']
         and record['publicKeys']==[],'native inspection must name the exact original signed JobTemplate')
    argv=[scope['cliBinary']['path'],'palw','resident-authority','inspect','--kind','job-template','--input',str(source),'--json']
    need(record['argv']==argv and type(record['exit']) is int and record['exit']==0
         and all(isinstance(record[key],str) and len(record[key].encode())<=NATIVE_INSPECTION_LIMIT
                 for key in ('stdout','stderr')),'only exact read-only native JobTemplate inspection is allowed')
    expected=api().decode(record['stdout'])
    need(isinstance(expected,dict) and set(expected)=={'version','kind','authorityId','genesis','profile','workerPolicy',
         'initialLease','initialAuthority','maximumSuccessorGenerations','firstSequence','endSequenceExclusive','jobsPerCycle',
         'maximumRewardSompi','maximumOriginalFeesSompi','maximumReviewFeesSompi','originalInputs','reviewInputs',
         'signaturesVerified','nativeAdmissionConfirmed'},'exact native JobTemplate inspection output required')
    need(type(expected['version']) is int and expected['version']==2 and expected['kind']=='job-template'
         and expected['signaturesVerified'] is True and expected['nativeAdmissionConfirmed'] is False
         and all(isinstance(expected[key],str) and re.fullmatch('[0-9a-f]{128}',expected[key])
                 for key in ('authorityId','genesis','profile','workerPolicy','initialLease','initialAuthority')),
         'native signed JobTemplate identity required; installation is not admission')
    need(expected['genesis']==scope['genesis'] and expected['profile']==scope['minimalProfileId']
         and expected['initialLease']==scope['initialLease'],'native JobTemplate belongs to another adopted lease/profile')
    actual=subprocess.run(argv,stdin=subprocess.DEVNULL,capture_output=True,text=True,timeout=30,
                          env={'PATH':'/usr/bin:/bin','LC_ALL':'C'})
    need(type(actual.returncode) is int and actual.returncode==0 and all(isinstance(value,str) and len(value.encode())<=NATIVE_INSPECTION_LIMIT
         for value in (actual.stdout,actual.stderr)),'native JobTemplate inspection rejected or exceeded its output bound')
    need(json.dumps(api().decode(actual.stdout),sort_keys=True,separators=(',',':'))==json.dumps(expected,sort_keys=True,separators=(',',':'))
         and actual.stderr==record['stderr'],'replayed native JobTemplate inspection differs')
    checked(scope['cliBinary']);checked(scope['inspection']);checked(row['sourceRef'])
    return expected

def validate_install_files(rows,protected,*,job_template=None):
    need(isinstance(rows,list) and rows and len(rows)<=128,'finite reviewed public config changes required')
    names=set()
    for row in rows:
        need(set(row)=={'node','sourceRef','targetPath','beforeSha256','newSha256','mode'} and row['node'] in (1,2,3,4),'exact public config change required')
        source=checked(row['sourceRef']);target=Path(row['targetPath']);root=F/f"node-{row['node']}/journal"
        is_template=target==JOB_TEMPLATE_TARGET
        need(target.parent==root and (target.suffix=='.json' or is_template) and target.name not in ('private-key.json','seed.json','wallet.json') and str(target) not in names,'public worker configuration target differs')
        need(row['newSha256']==row['sourceRef']['sha256'],'reviewed public config digest differs')
        old=protected['keysAndJournals'][str(root)].get(target.name)
        if is_template:validate_job_template_install(row,source,old,job_template)
        else:
            need(source.stat().st_size<=PUBLIC_CONFIG_LIMIT and source.suffix=='.json' and row['mode'] in (0o600,0o644),'bounded public config bytes/mode required')
            api().decode(source.read_bytes())
        need((None if old is None else old['sha256'])==row['beforeSha256'],'actual prior config bytes differ')
        names.add(str(target))
    return rows

def installed_job_template_stat(target,created,new_sha):
    actual=target.lstat()
    need(stat.S_ISREG(actual.st_mode) and not target.is_symlink() and target.resolve()==target
         and (actual.st_dev,actual.st_ino)==(created.st_dev,created.st_ino)
         and stat.S_IMODE(actual.st_mode)==0o600 and digest(target)==new_sha,
         'published JobTemplate must be the exact canonical newly created regular file')
    return actual

def install_public_files(rows,out):
    result=[]
    for i,row in enumerate(rows):
        source=checked(row['sourceRef']);target=Path(row['targetPath']);old=None;is_template=target==JOB_TEMPLATE_TARGET
        if is_template:
            need(type(row['node']) is int and row['node']==1 and row['beforeSha256'] is None
                 and type(row['mode']) is int and row['mode']==0o600 and source.suffix=='.borsh',
                 'only a new producer JobTemplate may be installed')
        if row['beforeSha256'] is None:need(not target.exists() and not target.is_symlink(),'new config already exists')
        else:
            need(target.is_file() and not target.is_symlink() and target.resolve()==target and digest(target)==row['beforeSha256'],'config changed before exact finite install')
            old=save_bytes(out/f'config-{i:03d}-previous.json',target.read_bytes())
        raw=source.read_bytes()
        if is_template:
            need(type(row['node']) is int and row['node']==1 and row['beforeSha256'] is None
                 and type(row['mode']) is int and row['mode']==0o600 and source.suffix=='.borsh'
                 and 0<len(raw)<=PUBLIC_CONFIG_LIMIT and hashlib.sha256(raw).hexdigest()==row['newSha256'],
                 'only reviewed new original JobTemplate bytes may be installed')
            need(target.parent.is_dir() and not target.parent.is_symlink() and target.parent.resolve()==target.parent,
                 'canonical producer journal required')
        temp=target.with_name('.'+target.name+'.minimal-install-'+str(os.getpid()))
        need(not temp.exists() and not temp.is_symlink(),'native config staging path already exists')
        fd=os.open(temp,os.O_WRONLY|os.O_CREAT|os.O_EXCL, row['mode'])
        try:
            os.fchmod(fd,row['mode'])
            with os.fdopen(fd,'wb') as f:
                f.write(raw);f.flush();os.fsync(f.fileno())
                created=os.fstat(f.fileno())
            if is_template:
                # Publish the complete signed bytes without replacing a file
                # created after the absence check. A failed publication leaves
                # its staging file for explicit review, never a blind retry.
                os.link(temp,target,follow_symlinks=False)
                installed_job_template_stat(target,created,row['newSha256'])
                temp.unlink()
            else:os.replace(temp,target)
            directory=os.open(target.parent,os.O_RDONLY)
            try:os.fsync(directory)
            finally:os.close(directory)
        except BaseException:
            # Leave any concrete partial staging artifact for inspection; never
            # replace the new config with the old one automatically.
            raise
        st=installed_job_template_stat(target,created,row['newSha256']) if is_template else target.stat()
        need(digest(target)==row['newSha256'],'installed config bytes differ')
        record=dict(row,previousArchive=old,installed={'path':str(target),'sha256':row['newSha256'],'bytes':st.st_size,'device':st.st_dev,'inode':st.st_ino,'mode':stat.S_IMODE(st.st_mode)})
        save(out/f'config-{i:03d}-installed.json',record);result.append(record)
    return result

def journal_delta(r,before,after,out=None):
    if r['workerStartupReview'] is None:return {'created':[],'changed':[],'removed':[]}
    files={x['targetPath'] for x in r['installFiles']};delta={'created':[],'changed':[],'removed':[]}
    for root,old in before['keysAndJournals'].items():
        new=after['keysAndJournals'][root]
        for name in sorted(set(old)|set(new)):
            path=str(Path(root)/name)
            if path in files or old.get(name)==new.get(name):continue
            if name not in new:delta['removed'].append({'path':path,'before':old[name]});continue
            row=dict(new[name],path=path)
            if name not in old:delta['created'].append(row)
            else:
                row['before']=old[name]
                need(name=='fast-cycle-progress.json' and Path(root).name=='journal','existing signed/native journal bytes changed')
                if out is not None:
                    need(new[name]['bytes']<=65536,'native progress diagnostic is unbounded')
                    raw=Path(path).read_bytes();api().decode(raw)
                    row['publicCopy']=save_bytes(out/f'progress-{len(delta["changed"])}.json',raw)
                delta['changed'].append(row)
    return delta

def validate_journal_delta(r,before,after,delta):
    if r['workerStartupReview'] is None:
        need(delta=={'created':[],'changed':[],'removed':[]},'pure reopen cannot add worker journals');return delta
    owner=module(read(r['plan'])['workerStartupReader'],'minimal_worker_native_delta')
    result=owner.validate_worker_journal_delta(r['workerStartupReview'],before,after,delta)
    need(result['schema']=='same-four-minimal-worker-journal-delta-v1' and result['status']=='PASS' and all(result[k]==delta[k] for k in ('created','changed','removed')),'native finite-authority journal delta review differs')
    return delta

def stopped(processes,topology,max_seconds):
    driver,_=process_tools();ids=[processes['launcher']['pid'],*[x['pid'] for x in processes['nodes']]]
    end=time.monotonic()+max_seconds
    while any(driver.process_command(pid) is not None for pid in ids):
        need(time.monotonic()<end,'graceful stop deadline reached; no force kill or rollback');time.sleep(.25)
    top=validate_topology(topology);ports={38200,38201,38202,38203}
    for row in top['node']:ports.update(row['ports'].values())
    for port in sorted(ports):
        result=subprocess.run(['/usr/sbin/lsof','-nP','-sTCP:LISTEN','-t',f'-iTCP:{port}'],capture_output=True,text=True,timeout=20)
        need(result.returncode==1 and not result.stdout.strip(),'isolated port remains occupied')
    for i in range(1,5):
        result=subprocess.run(['/usr/sbin/lsof','-t','+D',str(F/f'node-{i}/db')],capture_output=True,text=True,timeout=120)
        need(result.returncode==1 and not result.stdout.strip(),'same DB still has an open owner')
    return {'oldPids':ids,'allStopped':True,'portsFree':True,'fourDatabasesClosed':True,'forceKill':False}

def new_processes(launch,spec):
    driver,stack=process_tools();leader=stack.process_record(driver,launch['launcherPid']);rows=[]
    need(leader['argv']==launch['launcherArgv'] and leader['environment']==launch['launcherEnvironment'] and leader['cwd']==launch['cwd'],'new launcher exec differs')
    ready=read(launch['ready'])
    for x in ready['nodes']:
        n=x['node'];r=stack.process_record(driver,x['pid'],Path(spec['nodeBinary']['path']));expected=spec['nodes'][n-1]
        need(r['ppid']==leader['pid'] and r['argv']==expected['argv'] and r['cwd']==expected['cwd'] and r['environment']==expected['environment'],'new actual native child differs')
        r.update(node=n,port=38119+n,mappedExecutable=spec['nodeBinary']['path'],binarySha256=spec['nodeBinary']['sha256']);rows.append(r)
    return process_set({'launcher':leader,'nodes':rows},spec['nodeBinary'],spec['topology'])

def native_startup_receipts(out,after):
    records=[]
    for n,row in enumerate(after['native']['reports'],1):
        raw=(out/f'node-{n}.log').read_text(errors='replace');matches=STARTUP_LINE.findall(raw)
        need(len(matches)==1,'one actual native cold-start witness log required')
        tip,daa,epoch,root,floor=matches[0];v=row['nativeView']
        need(v is not None and tip==row['checkpoint']['block'] and int(daa)==row['checkpoint']['daa'] and root==v['nativePostStateRoot'],'native startup witness disagrees with accepted current state')
        need(int(floor)>=row['block']['header']['timestamp'],'native clock resume floor precedes accepted header')
        records.append({'node':n,'acceptedParent':tip,'daa':int(daa),'importEpoch':int(epoch),'nativeStateRoot':root,'clockFloorMs':int(floor),'publicLogLine':'[private-native-startup] accepted tip='+tip+' DAA='+daa+' import_epoch='+epoch+' state='+root+' clock_floor_ms='+floor})
    return save(out/'native-startup.json',{'schema':'same-four-minimal-native-startup-witness-display-v1','nodes':records,'nativeWitnessConstructedByHelper':False,'helperClockWrites':0})

def log_bindings(out,processes):
    rows=[]
    for row in processes['nodes']:
        n=row['node'];path=out/f'node-{n}.log';st=path.stat();need(path.is_file() and not path.is_symlink() and path.resolve()==path,'new native log identity differs')
        offset=0;fence=None
        with path.open('rb') as f:
            for line in f:
                offset+=len(line)
                if not line.endswith(b'\n'):break
                ack=CLOCK_ACK.search(line);start=CLOCK_START.search(line)
                if start or (ack and int(ack[2])>=int(ack[1])):
                    fence={'offsetEnd':offset,'lineSha256':hashlib.sha256(line).hexdigest(),'kind':'clock-start' if start else 'clock-ack'};break
        need(fence is not None,'actual new native clock startup/ack fence is missing')
        started=subprocess.check_output(['/bin/ps','-p',str(row['pid']),'-o','lstart='],text=True,env={'PATH':'/usr/bin:/bin','LC_ALL':'C'}).strip()
        rows.append({'seat':n,'pid':row['pid'],'logPath':str(path),'device':st.st_dev,'inode':st.st_ino,
            'startOffset':0,'processStart':' '.join(started.split()),'nativeStartupFence':fence})
    return rows

def acknowledgements(operation_ref):
    op=read(operation_ref);launch=read(op['launch']);rows=launch['nodeLogs'];proc=read(op['processProof'])
    need([r['seat'] for r in rows]==[1,2,3,4],'four actual current child log bindings required')
    for log,node in zip(rows,proc['nodes']):
        need(log['pid']==node['pid'] and log['processStart']==' '.join(node['started'].split()) and log['startOffset']==0 and Path(log['logPath']).parent==Path(launch['spec']['path']).parent,'actual exclusive native child log differs')
    return {'launchReceipt':op['launch'],'nodes':rows}

def verify_live_logs(value):
    for row in value['nodes']:
        path=Path(row['logPath']);st=path.stat();need(not path.is_symlink() and path.resolve()==path and (st.st_dev,st.st_ino)==(row['device'],row['inode']),'native acknowledgement log identity changed')
        started=subprocess.check_output(['/bin/ps','-p',str(row['pid']),'-o','lstart='],text=True,env={'PATH':'/usr/bin:/bin','LC_ALL':'C'}).strip()
        need(' '.join(started.split())==row['processStart'],'native acknowledgement PID was reused')
        fence=row['nativeStartupFence'];offset=0;found=False
        with path.open('rb') as f:
            for line in f:
                offset+=len(line)
                if offset==fence['offsetEnd']:
                    need(line.endswith(b'\n') and hashlib.sha256(line).hexdigest()==fence['lineSha256'],'native startup clock fence changed');found=True;break
                if offset>fence['offsetEnd']:break
        need(found,'native startup fence disappeared')
    return value

def marker_receipts(out):
    rows=[]
    for i in range(1,5):
        db=F/f'node-{i}/db'
        # Exact public native marker files only; never synthesize transition
        # JSON or rewrite either endpoint. Their bytes originate in Rust.
        intent=db/'rfc12-private-probe-minimal-transition-v1.json';current=db/'rfc12-private-probe-v1.json'
        need(intent.is_file() and current.is_file() and not intent.is_symlink() and not current.is_symlink(),'native marker intent/current endpoint missing')
        rows.append({'node':i,'intent':save_bytes(out/f'node-{i}-native-intent.json',intent.read_bytes()),'currentMarker':save_bytes(out/f'node-{i}-native-marker.json',current.read_bytes())})
    return rows

def execute(review_ref,out):
    r=validate_review(review_ref);p=read(r['plan']);h=validate_handoff(r['sourceHandoff']);child=None;phase='before'
    try:
        disk_guard();before=capture_for_review(r)
        need(before['clock']==h['clock'] and before['protected']==read(h['protectedEvidence']),'source clock/protected evidence changed after review')
        need(before['native']['metadata']==r['metadataBefore'],'actual native predecessor metadata changed')
        save(out/'publication-prestop.json',check_local_packets(before['processes'],before['native']))
        save(out/'before.json',before)
        save(out/'intent.json',{'review':review_ref,'before':reference(out/'before.json'),'oldProcesses':before['processes'],'automaticRollback':False,'clockWrites':0,'permitWrites':0,'newBlocksRequested':0})
        phase='graceful-stop'
        need(process_set(before['processes'],h['nodeBinary'],h['topology'])==before['processes'],'source process changed before exact launcher signal')
        os.kill(before['processes']['launcher']['pid'],signal.SIGTERM)
        save(out/'stopped.json',stopped(before['processes'],h['topology'],p['maxStopSeconds']))
        source=read(h['sourcePlan'])
        need(protected_snapshot(source['protectedScopes'],source['retainedInputs'])==before['protected'] and clock_snapshot(r['clockLineage'])==before['clock'],'stop changed retained inputs or clock')
        phase='finite-public-config-install'
        installed=install_public_files(r['installFiles'],out)
        save(out/'installed-files.json',installed)
        phase='native-start'
        launcher=dict(LAUNCHER);checked(launcher)
        spec={'schema':'same-four-minimal-native-launch-spec-v1','owner':reference(__file__),'review':review_ref,'output':str(out),
            'sourceCommit':r['sourceCommit'],'nodeBinary':r['nodeBinary'],'cliBinary':r['cliBinary'],'metadata':r['metadataAfter'],
            'topology':r['topology'],'nodes':r['nodes'],'startupRequirements':r['startupRequirements'],
            'maxStartupSeconds':p['maxStartupSeconds'],'maxStopSeconds':p['maxStopSeconds']}
        spec_ref=save(out/'launch-spec.json',spec);validate_launch_spec(spec_ref)
        owner=reference(__file__)
        argv=[sys.executable,'-Bu',launcher['path'],'--spec',spec_ref['path'],'--spec-sha256',spec_ref['sha256'],'--owner',owner['path'],'--owner-sha256',owner['sha256'],'--out',str(out)]
        shell=[SHELL['path'],'-f','-c',SHELL_TEXT,'same-four-minimal-native-stack-preexec',*argv]
        env=r['launcherEnvironment'];disk_guard()
        with (out/'launcher.log').open('xb') as stream:
            child=subprocess.Popen(shell,cwd=REPO,env=env,stdin=subprocess.DEVNULL,stdout=stream,stderr=subprocess.STDOUT,start_new_session=True)
        deadline=time.monotonic()+p['maxStartupSeconds']
        while not (out/'launcher-ready.json').is_file():
            need(child.poll() is None and time.monotonic()<deadline,'native launcher did not become ready within its finite bound');time.sleep(.25)
        stack_ref=reference(out/'native-stack-exec.json');stack=read(stack_ref)
        need(stack['spec']==spec_ref and stack['pid']==child.pid and stack['sourceCommit']==r['sourceCommit'] and stack['mainStackSoftBytes']==stack['mainStackHardBytes']==MAIN_STACK and stack['rustMinStackBytes']==THREAD_STACK and stack['pythonStackLimitWrites']==0,'actual inherited native stack receipt differs')
        launch={'schema':'same-four-minimal-native-launch-v1','launcherPid':child.pid,'launcherArgv':argv,'launcherEnvironment':env,'cwd':str(REPO),
            'node':r['nodeBinary']['path'],'nodeSha256':r['nodeBinary']['sha256'],'cli':r['cliBinary']['path'],'cliSha256':r['cliBinary']['sha256'],
            'sourceCommit':r['sourceCommit'],'spec':spec_ref,'stackReceipt':stack_ref,'ready':reference(out/'launcher-ready.json'),
            'nodeEnvironments':{str(x['node']):x['environment'] for x in r['nodes']},'checkpoint':r['checkpoint'],'priorLaunch':h['launch']}
        processes=new_processes(launch,spec)
        process_tools()[0].validate_pid_transition(before['processes'],processes)
        phase='native-held-after'
        while True:
            try:after=capture_for_review(r,processes=processes,binary=r['nodeBinary'],topology=r['topology'],installed=r['kind']=='minimal-finite-worker-install');break
            except (OSError,ConnectionError):
                need(child.poll() is None and time.monotonic()<deadline,'native held proof failed within finite startup budget');time.sleep(.25)
            except RuntimeError as exc:
                need(any(t in str(exc) for t in ('not synchronized/stable','status store is changing','historical import metadata is changing','next bounded slice')),'native held proof failed: '+str(exc))
                need(child.poll() is None and time.monotonic()<deadline,'native stable proof exceeded finite startup budget');time.sleep(.25)
        need(after['native']['metadata']==r['metadataAfter'] and after['clock']==before['clock'],'native metadata/unchanged clock lineage differs')
        delta=journal_delta(r,before['protected'],after['protected'],out)
        validate_journal_delta(r,before['protected'],after['protected'],delta)
        compare_protected(before['protected'],after['protected'],r['allowedProtectedAdditions'],r['installFiles'],delta)
        for row in after['native']['reports']:
            v=row['nativeView'];need(v is not None and v['configuredMinimalActivation']==r['activationId'],'configured native activation differs')
            need(v['nativeMinimalActivation']==(r['activationId'] if r['kind'] in ('minimal-same-profile-reopen','minimal-finite-worker-install') else None),'retained native activation state differs')
        startup=native_startup_receipts(out,after);after_ref=save(out/'after.json',after)
        launch['nodeLogs']=log_bindings(out,after['processes']);launch_ref=save(out/'launch.json',launch)
        telemetry_readback=None
        if 'telemetryConfigs' in r:
            telemetry_readback=save(out/'telemetry-startup-readback.json',telemetry_startup_readback(
                r['telemetryConfigs'],after['processes'],launch['nodeLogs'],r['sourceCommit']))
        process_ref=save(out/'processes-after.json',after['processes']);protected_after=save(out/'protected-after.json',after['protected'])
        native_after=save(out/'native-after.json',after['native'])
        result={'schema':'same-four-minimal-native-runtime-operation-v1','status':'PASS_REOPENED_HELD','owner':reference(__file__),
            'kind':r['kind'],'review':review_ref,'before':reference(out/'before.json'),'after':after_ref,'launch':launch_ref,
            'processProof':process_ref,'protectedBefore':h['protectedEvidence'],'protectedAfter':protected_after,'nativeStartup':startup,
            'nativeAfter':native_after,'workerJournalDelta':save(out/'worker-journal-delta.json',delta),
            'originBefore':before['clock']['origin'],'originAfter':after['clock']['origin'],'clockBefore':before['clock']['command'],'clockAfter':after['clock']['command'],
            'markerTransitions':marker_receipts(out) if r['kind']!='qualified-binary-switch' else [],
            'installedFiles':reference(out/'installed-files.json'),'workerStartupReview':r['workerStartupReview'],
            'newBlocks':0,'helperClockWrites':0,'permitWrites':0,'signatures':0,'submissions':0,'databaseCopies':0,'databaseRestores':0,
            'poolClears':0,'journalClears':0,'automaticRetry':False,'automaticRollback':False,'forcedWorkerSuppression':False,
            **({'telemetryStartupReadback':telemetry_readback} if telemetry_readback is not None else {})}
        operation=save(out/'operation.json',result)
        source_capture=save(out/'source-capture.json',{'checkpoint':dict(after['native']['checkpoint'],**after['native']['metadata']),
            'launch':launch,'processes':after['processes'],'protected':after['protected']['keysAndJournals'],'native':after['native'],
            'clock':after['clock']['command'],'origin':after['clock']['origin'],'permitAbsent':True})
        if r['kind']=='minimal-activation':
            restart=save(out/'restart-native.json',api().capture_restart(p['activationPlan'],p['activationReview']))
            step=save(out/'activation-step.json',api().step_value(p['activationPlan'],p['activationReview'],restart))
            wrapper=save(out/'activation-controller-input.json',{'schema':'same-four-minimal-activation-controller-v1',
                'owner':reference(__file__),'nativeStep':step,'runtimeOperation':operation})
            load_activation_step(wrapper)
            return {'operation':operation,'activationStep':wrapper,'nativeActivationStep':step,'sourceCapture':source_capture,'readyForResidentMining':False}
        if r['kind'] in ('minimal-same-profile-reopen','minimal-finite-worker-install'):
            context=save(out/'runtime-context.json',reopened_context_value(review_ref,operation))
            result={'operation':operation,'runtimeContext':context,'sourceCapture':source_capture,'readyForResidentMining':False,'workerRuntime':None}
            if r['kind']=='minimal-finite-worker-install':
                wrapper={'schema':'same-four-minimal-worker-installation-operation-v1','status':'PASS','startupReview':r['workerStartupReview'],
                    'runtimeContext':r['runtimeContext'],'nativeOperation':operation,'afterRuntimeContext':context,'launch':launch_ref,
                    'processProof':process_ref,'nativeAfter':native_after,
                    'protectedBefore':h['protectedEvidence'],'protectedAfter':protected_after,
                    'installedFiles':reference(out/'installed-files.json'),'manualJobSubmissions':0}
                result['workerInstallationOperation']=save(out/'worker-installation-operation.json',wrapper)
            return result
        return {'operation':operation,'sourceCapture':source_capture,'newNativeDiagnosticsAvailable':True,'minimalAdopted':False}
    except BaseException as exc:
        save(out/'failure.json',{'phase':phase,'errorType':type(exc).__name__,'error':str(exc),'launcherPid':None if child is None else child.pid,
            'automaticRetry':False,'automaticRollback':False,'liveProcessesRequireInspection':child is not None,
            'clockWrites':0,'permitWrites':0,'newBlocksRequested':0,'databaseRestores':0,'signatures':0,'submissions':0})
        raise

def _operation_records(item):
    op=read(item);r=validate_review(op['review']);h=validate_handoff(r['sourceHandoff']);before=read(op['before']);after=read(op['after'])
    need(op['schema']=='same-four-minimal-native-runtime-operation-v1' and op['status']=='PASS_REOPENED_HELD' and op['owner']==reference(__file__) and op['kind']==r['kind'],'actual native startup operation required')
    need(all(op[k]==0 for k in ('newBlocks','helperClockWrites','permitWrites','signatures','submissions','databaseCopies','databaseRestores','poolClears','journalClears')) and all(op[k] is False for k in ('automaticRetry','automaticRollback','forcedWorkerSuppression')),'runtime operation exceeds reviewed reopen scope')
    validate_held(before['native'],r['checkpoint']);validate_capture(after['native']);need(after['native']['checkpoint']==r['checkpoint'],'native reopened checkpoint changed')
    if r['kind']!='minimal-finite-worker-install':validate_held(after['native'],r['checkpoint'])
    need(before['native']['metadata']==r['metadataBefore'] and after['native']['metadata']==r['metadataAfter'] and before['clock']==after['clock'] and op['originBefore']==op['originAfter']==r['clockLineage']['origin'],'native metadata/clock lineage differs')
    delta=read(op['workerJournalDelta']);validate_journal_delta(r,before['protected'],after['protected'],delta)
    compare_protected(before['protected'],after['protected'],r['allowedProtectedAdditions'],r['installFiles'],delta)
    need(op['protectedBefore']==h['protectedEvidence'] and before['protected']==read(op['protectedBefore']) and after['protected']==read(op['protectedAfter']) and after['processes']==read(op['processProof']) and after['native']==read(op['nativeAfter']),'actual protected/process/native receipts differ')
    process_tools()[0].validate_pid_transition(before['processes'],after['processes'])
    launch=read(op['launch']);spec=validate_launch_spec(launch['spec']);stack=read(launch['stackReceipt']);startup=read(op['nativeStartup'])
    need(spec['review']==op['review'] and stack['spec']==launch['spec'] and stack['pid']==launch['launcherPid'] and stack['sourceCommit']==r['sourceCommit'] and stack['mainStackSoftBytes']==stack['mainStackHardBytes']==MAIN_STACK and stack['rustMinStackBytes']==THREAD_STACK and stack['pythonStackLimitWrites']==0,'native launch/stack evidence differs')
    need([x['node'] for x in startup['nodes']]==[1,2,3,4] and startup['nativeWitnessConstructedByHelper'] is False and startup['helperClockWrites']==0,'native startup witness display missing')
    for witness,row in zip(startup['nodes'],after['native']['reports']):
        v=row['nativeView'];need(v is not None and witness['acceptedParent']==r['checkpoint']['block'] and witness['daa']==r['checkpoint']['daa'] and witness['nativeStateRoot']==v['nativePostStateRoot'],'actual native startup does not bind accepted post-state')
    if 'telemetryConfigs' in r:
        need('telemetryStartupReadback' in op,'actual telemetry startup readback is missing')
        telemetry_startup_readback(r['telemetryConfigs'],after['processes'],launch['nodeLogs'],
            r['sourceCommit'],prior=read(op['telemetryStartupReadback']))
    else:need('telemetryStartupReadback' not in op,'unreviewed telemetry startup receipt')
    installed=read(op['installedFiles']);need(len(installed)==len(r['installFiles']) and op['workerStartupReview']==r['workerStartupReview'],'finite install receipt differs')
    for actual,expected in zip(installed,r['installFiles']):
        need(all(actual[k]==v for k,v in expected.items()) and actual['installed']['path']==expected['targetPath'] and actual['installed']['sha256']==expected['newSha256'],'actual installed public config differs')
        if expected['beforeSha256'] is None:need(actual['previousArchive'] is None,'new configuration claims an old archive')
        else:need(actual['previousArchive']['sha256']==expected['beforeSha256'],'old public config archive differs');checked(actual['previousArchive'])
    return op,r,before,after

def validate_operation(item):
    """Pure public receipt validator for the worker-installation owner."""
    op,r,_,_=_operation_records(item)
    return dict(op,nativeOperation=item,startupReview=r['workerStartupReview'],runtimeContext=r['runtimeContext'],sourceCommit=r['sourceCommit'])

def load_activation_step(item):
    """Typed controller wrapper adds actual new-process acknowledgement logs.
    The original native step/proofs remain byte-for-byte owned by ACTIVATION.
    """
    wrapper=read(item)
    need(set(wrapper)=={'schema','owner','nativeStep','runtimeOperation'} and wrapper['schema']=='same-four-minimal-activation-controller-v1' and wrapper['owner']==reference(__file__),'actual activation controller wrapper required')
    op,r,_,after=_operation_records(wrapper['runtimeOperation']);step=api().load_activation_step(wrapper['nativeStep']);p=read(r['plan'])
    need(r['kind']=='minimal-activation' and step['plan']==p['activationPlan'] and step['review']==p['activationReview'] and step['controllerInputs']['initialParent']==after['native']['checkpoint'],'native activation step belongs to another restart')
    inputs=dict(step['controllerInputs'],clockAcknowledgements=acknowledgements(wrapper['runtimeOperation']))
    return dict(step,baseStep=wrapper['nativeStep'],nativeRuntimeOperation=wrapper['runtimeOperation'],controllerInputs=inputs)

def verify_activation_edge(item,observation,index):
    step=load_activation_step(item)
    return api().verify_activation_edge(step['baseStep'],observation,index)

def _verify_running(operation_ref,current=None):
    op,r,_,after=_operation_records(operation_ref)
    process=process_set(read(op['processProof']),r['nodeBinary'],r['topology'])
    ack=verify_live_logs(acknowledgements(operation_ref))
    native=observe_four(require_minimal=True,ancestry=None if current is None else current['proofChild']['block'])
    if current is None:need(native['checkpoint']==r['checkpoint'],'activation has already advanced before the finite controller starts')
    else:need(native['metadata']==current['metadataAfter'] and all(x['nativeView']['nativeMinimalActivation']==x['nativeView']['configuredMinimalActivation']==current['activationId'] for x in native['reports']),'running adopted native profile differs')
    dirs=read(op['protectedAfter'])['directories']
    for row in dirs:
        st=Path(row['path']).stat();need((st.st_dev,st.st_ino)==(row['device'],row['inode']),'running same-four DB/journal directory identity changed')
    return {'schema':'same-four-minimal-running-runtime-verification-v1','status':'PASS','runtimeOperation':operation_ref,
        'launchReceipt':op['launch'],'processProof':op['processProof'],'clockAcknowledgements':ack,
        'currentCheckpoint':native['checkpoint'],'nativeCapture':native,'nodeOperations':0}

def verify_activation_runtime(item):
    step=load_activation_step(item)
    return _verify_running(step['nativeRuntimeOperation'])

def verify_running_context(item):
    """Read-only; caller already owns shared native/fleet locks."""
    c=load_runtime_context(item)
    return _verify_running(c['nativeRuntimeOperation'],c)

def reopened_context_value(review_ref,operation_ref,depth=0):
    op,r,before,after=_operation_records(operation_ref)
    need(op['review']==review_ref and r['kind'] in ('minimal-same-profile-reopen','minimal-finite-worker-install'),'same-profile native operation required')
    previous=origin_context(r['runtimeContext'],depth)
    need(all(x['nativeView']['configuredMinimalActivation']==x['nativeView']['nativeMinimalActivation']==previous['activationId'] for x in after['native']['reports']),'reopen lost actual native adoption')
    v=dict(previous)
    v.update(contextKind=r['kind'],owner=reference(__file__),previousContext=r['runtimeContext'],
        restartReview=review_ref,reopenOperation=operation_ref,currentCheckpoint=after['native']['checkpoint'],
        launcher=op['launch'],processProof=op['processProof'],protectedEvidence=op['protectedAfter'],topology=r['topology'],
        nativeRuntimeOperation=operation_ref,clockAcknowledgements=acknowledgements(operation_ref),
        workerRuntime=None,readyForResidentMining=False)
    return v

def finalize_activation(operation_ref,step_ref,controller_ref,out):
    op,r,before,after=_operation_records(operation_ref);p=read(r['plan']);step=load_activation_step(step_ref);native_step=step['baseStep']
    need(r['kind']=='minimal-activation' and step['plan']==p['activationPlan'] and step['review']==p['activationReview'],'actual initial migration/step differs')
    controller=read(controller_ref);prepared=read(controller['prepared'])
    need(controller['schema']=='same-four-minimal-finite-controller-operation-v1' and controller['status']=='PASS_FINITE_NATIVE_EDGES' and prepared['input']==step_ref and prepared['contextReader']==reference(__file__) and controller['result']['selectedChildren']==2,'actual two-edge controller receipt required')
    edges=[read(x) for x in controller['result']['edges']]
    need(len(edges)==2 and [x['index'] for x in edges]==[1,2],'first/proof accepted edge receipts required')
    first_ref=edges[0]['activationProof'];proof_ref=edges[1]['activationProof']
    first=api().validate_edge(first_ref,native_step,1);proof=api().validate_edge(proof_ref,native_step,2)
    # Refresh fixed native proof/process evidence at the real second child.
    fresh=api().verify_activation_edge(native_step,{'block':proof['checkpoint']['block']},2)
    need(fresh['checkpoint']==proof['checkpoint'] and fresh['reports'][0]['firstChild']==proof['reports'][0]['firstChild'] and fresh['reports'][0]['proofChild']==proof['reports'][0]['proofChild'],'actual adoption suffix changed before context mint')
    h=validate_handoff(r['sourceHandoff']);source=read(h['sourcePlan']);guarded=protected_snapshot(source['protectedScopes'],source['retainedInputs'])
    compare_protected(before['protected'],guarded)
    process=process_set(read(op['processProof']),r['nodeBinary'],r['topology'])
    value={'schema':'same-four-minimal-activation-operation-v1','status':'PASS','plan':p['activationPlan'],'review':p['activationReview'],'restartObservation':step['restartObservation'],
        'nativeRestartOperation':operation_ref,'controllerOperation':controller_ref,'launch':op['launch'],
        'processProof':save(out/'processes-final.json',process),'protectedBefore':op['protectedBefore'],'protectedAfter':save(out/'protected-final.json',guarded),
        'markerTransitions':op['markerTransitions'],'originBefore':op['originBefore'],'originAfter':reference(CLOCK/'origin.json'),
        'helperClockWrites':0,'signatures':0,'submissions':0,'databaseCopies':0,'poolClears':0,'journalClears':0,
        'automaticRollback':False,'forcedWorkerSuppression':False,'selectedChildren':2,'newBlocks':2,
        'firstChild':first['checkpoint'],'proofChild':proof['checkpoint']}
    item=save(out/'activation-operation.json',value)
    context=save(out/'runtime-context.json',api().context_value(native_step,item,first_ref,proof_ref))
    return {'operation':item,'runtimeContext':context,'readyForResidentMining':False,'workerRuntime':None}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('mode',choices=('capture-source','activation-preflight','prepare','execute','finalize-activation'))
    for key in ('plan','review','operation','step','controller','handoff'):p.add_argument('--'+key);p.add_argument('--'+key+'-sha256')
    p.add_argument('--out',required=True);a=p.parse_args();os.umask(0o077)
    need(__debug__ and sys.platform=='darwin','authorized unoptimized Mac required')
    def arg(key):
        v={'path':getattr(a,key),'sha256':getattr(a,key+'_sha256')};checked(v);return v
    if a.mode=='prepare':
        result=review_runtime_plan(arg('plan'));out=output_dir(a.out);print(json.dumps({'review':save(out/'review.json',result),'liveOperations':0}));return
    if a.mode=='activation-preflight':
        out=output_dir(a.out);print(json.dumps({'preflight':prepare_activation_preflight(arg('handoff'),out),'liveOperations':0}));return
    with api().locks():
        out=output_dir(a.out)
        if a.mode=='capture-source':result={'handoff':capture_source(arg('plan'),out),'nodeOperations':0}
        elif a.mode=='execute':result=execute(arg('review'),out)
        else:result=finalize_activation(arg('operation'),arg('step'),arg('controller'),out)
        print(json.dumps(result),flush=True)

if __name__=='__main__':main()
