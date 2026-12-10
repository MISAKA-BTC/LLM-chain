#!/usr/bin/env python3
"""Owned same-four launcher. Only a pinned, reconstructed native-runtime spec
may enter this process. Stack limits are inherited from the existing pinned
shell transport; Python never changes them. No job, packet, clock, key or
transaction is created here. The ordinary native workers own their work.
"""
from __future__ import annotations
import argparse, hashlib, importlib.util, json, os, resource, signal
import subprocess, sys, time
from contextlib import closing
from pathlib import Path

# This successor serves only the integrated owner. The original evidence
# launcher retains its own historical owner; it is not a fallback here.
HERE=Path('/Users/wata/Downloads/palw-testnet-work/rdc-wip-c462-merge/scripts/drills/isolated-resident-controller/activation')

def load_owner(item):
    if (not isinstance(item,dict) or set(item)!={'path','sha256'}
            or not isinstance(item['path'],str) or not isinstance(item['sha256'],str)):
        raise RuntimeError('exact runtime owner reference required')
    p=Path(item['path'])
    if (p!=HERE/'minimal_native_runtime_v1.py' or not p.is_file() or p.is_symlink()
            or p.resolve(strict=True)!=p
            or hashlib.sha256(p.read_bytes()).hexdigest()!=item['sha256']):
        raise RuntimeError('changed runtime owner')
    s=importlib.util.spec_from_file_location('minimal_native_runtime_owner',p)
    m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m

def run(spec_ref,owner_ref,out):
    m=load_owner(owner_ref);spec=m.validate_launch_spec(spec_ref)
    m.need(spec['owner']==owner_ref and spec['output']==str(out),'launcher owner/output differs')
    limits=resource.getrlimit(resource.RLIMIT_STACK)
    m.need(limits==(m.MAIN_STACK,m.MAIN_STACK),'pinned shell did not apply inherited native stack')
    m.need(os.environ.get('RUST_MIN_STACK')==str(m.THREAD_STACK),'native thread stack differs')
    m.save(out/'native-stack-exec.json',{
        'schema':'same-four-minimal-native-stack-exec-v1','status':'LIMITS_VERIFIED_BEFORE_EXEC',
        'owner':owner_ref,'helper':m.reference(__file__),'spec':spec_ref,
        'pid':os.getpid(),'parentPid':os.getppid(),'sourceCommit':spec['sourceCommit'],
        'mainStackSoftBytes':limits[0],'mainStackHardBytes':limits[1],
        'rustMinStackBytes':m.THREAD_STACK,'shellTransport':spec['startupRequirements']['shellTransport'],
        'pythonStackLimitWrites':0,'threadCountsChanged':False,
        'clockWrites':0,'signatures':0,'submissions':0})
    rpc=m.api().module(m.api().RPC_HELPER,'minimal_launch_wrpc')
    children=[];stopping=False
    def stop_requested(signum,frame):
        nonlocal stopping
        stopping=True
        raise KeyboardInterrupt('owned launcher received signal '+str(signum))
    signal.signal(signal.SIGTERM,stop_requested)
    signal.signal(signal.SIGINT,stop_requested)
    deadline=time.monotonic()+spec['maxStartupSeconds']
    error=None
    try:
        # Preserve the existing follower-before-producer order and exact actual
        # producer argv. No fee/outpoint or worker flag is selected by Python.
        for seat in (2,3,4,1):
            m.disk_guard()
            row=spec['nodes'][seat-1]
            with (out/f'node-{seat}.log').open('xb') as log:
                p=subprocess.Popen(row['argv'],cwd=row['cwd'],env=row['environment'],
                    stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
            children.append((seat,p))
            while True:
                m.need(p.poll() is None,'owned native child exited before readiness')
                m.need(time.monotonic()<deadline,'finite native startup deadline reached')
                try:
                    with closing(rpc.WsRpc(port=38119+seat,timeout=2)) as peer:
                        status=peer.call('getPalwNodeStatus')
                    m.need(m.status_metadata(status)==spec['metadata'],'native startup metadata differs')
                    break
                except (OSError,ConnectionError,RuntimeError) as exc:
                    if isinstance(exc,RuntimeError) and 'metadata differs' in str(exc):raise
                    time.sleep(.25)
        # Restore only the same isolated loopback star used by the old launcher.
        for seat in (2,3,4):
            with closing(rpc.WsRpc(port=38119+seat,timeout=5)) as peer:
                peer.call('addPeer',{'peerAddress':{'ip':'127.0.0.1','port':38100},'isPermanent':True})
        m.save(out/'launcher-ready.json',{
            'schema':'same-four-minimal-launcher-ready-v1','spec':spec_ref,'owner':owner_ref,
            'launcherPid':os.getpid(),'nodes':[{'node':n,'pid':p.pid} for n,p in sorted(children)],
            'sourceCommit':spec['sourceCommit'],'metadata':spec['metadata'],
            'restoredLoopbackLinks':3,'newBlocksRequested':0,'clockWrites':0,'permitWrites':0,
            'signatures':0,'submissions':0,'databaseCopies':0})
        while True:
            m.disk_guard()
            m.need(all(p.poll() is None for _,p in children),'owned native child stopped')
            time.sleep(.5)
    except BaseException as exc:
        error={'type':type(exc).__name__,'message':str(exc),'requestedStop':stopping}
        raise
    finally:
        # Cleanup concerns only the children this launcher created. It never
        # restores a database or restarts the old profile after a marker intent.
        for _,p in children:
            if p.poll() is None:p.send_signal(signal.SIGTERM)
        end=time.monotonic()+spec['maxStopSeconds'];rows=[]
        for n,p in children:
            try:p.wait(timeout=max(.1,end-time.monotonic()))
            except subprocess.TimeoutExpired:pass
            rows.append({'node':n,'pid':p.pid,'exit':p.poll()})
        m.save(out/'launcher-stopped.json',{'schema':'same-four-minimal-launcher-stopped-v1',
            'spec':spec_ref,'error':error,'children':rows,'allOwnedChildrenStopped':all(r['exit'] is not None for r in rows),
            'forceKill':False,'automaticRetry':False,'automaticRollback':False,
            'clockWrites':0,'permitWrites':0,'databaseRestores':0})

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ('spec','owner'):p.add_argument('--'+key,required=True);p.add_argument('--'+key+'-sha256',required=True)
    p.add_argument('--out',required=True);a=p.parse_args()
    if not __debug__ or sys.platform!='darwin':raise RuntimeError('authorized unoptimized Mac required')
    os.umask(0o077)
    run({'path':a.spec,'sha256':a.spec_sha256},{'path':a.owner,'sha256':a.owner_sha256},Path(a.out))

if __name__=='__main__':main()
