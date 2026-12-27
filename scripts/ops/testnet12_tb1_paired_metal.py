"""Private nonce worker for one phase of the supervised two-job run. Reads no keys."""
from hashlib import sha256
import importlib.util
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import time
from types import SimpleNamespace

SOURCE=Path(__file__).resolve().parents[1]/'drills/tfo3-heartbeat-metal'
BINARY=Path('/Users/wata/Downloads/palw-testnet-work/mac-devnet-final-calendar/variable-clock/heartbeat-metal-search')
PINS={SOURCE/'worker.py':'3e8dd9a9afdf98433c3e89413ec410cb0be75e0388501591251c90e0a5102d42',
      SOURCE/'heartbeat.metal':'fca7cb2bf3f80fbb8ec6a07a934764f6aa654d05fe38e24c59ba00e5246bfd7c',
      BINARY:'afe9590cf86bb92e5232f33e3307f70d2af7bf43ca0748b83e8ff5c320d1f04a'}
PHASES=('opening','split','recovery','standby','drive')


def require(ok,reason):
    if not ok:
        raise ValueError(reason)


def pinned():
    for path,pin in PINS.items():
        require(path.resolve(strict=True)==path and sha256(path.read_bytes()).hexdigest()==pin,
                'different heartbeat helper')
    require(os.access(BINARY,os.X_OK),'missing Metal helper')


def worker_for_private_network():
    pinned()
    spec=importlib.util.spec_from_file_location('heartbeat',SOURCE/'worker.py')
    worker=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(worker)
    network=b'devnet-1'
    prefix=struct.pack('<H',len(network))+network
    def inputs(work):
        require((work['version'],work['network'],work['algo'])==(1,network.decode(),8),'foreign nonce request')
        prehash=bytes.fromhex(work['prehash'])
        require(len(prehash)==64,'invalid nonce request')
        first=prefix+prehash
        final=prefix+b'\x08'+prehash+struct.pack('<QI',work['timestamp'],work['bits'])
        sha=(worker.DOMAIN+first+bytes(8)+b'\x06').ljust(143,b'\0')+b'\x80'
        return (first.ljust(128,b'\0')+sha[:72].ljust(200,b'\0')+sha[72:]
                +(final+bytes(8)+b'\x80\x00').ljust(256,b'\0'),first,final)
    worker.inputs=inputs
    shader=(SOURCE/'heartbeat.metal').read_text()
    delta=len(network)-len(b'testnet-12')
    for before,after in ([(f'[{n}+i]',f'[{n+delta}+i]') for n in (76,31,89,99,163)]
                         +[(f',{n},true)',f',{n+delta},true)') for n in (212,355)]):
        require(shader.count(before)==1,'unexpected kernel layout')
        shader=shader.replace(before,after)
    return worker,shader


def main(path,pin):
    require(__debug__ and sys.flags.isolated and path.resolve(strict=True)==path,'unexpected heartbeat invocation')
    raw=path.read_bytes()
    require(sha256(raw).hexdigest()==pin,'different heartbeat intent')
    row=json.loads(raw)
    control=path.parent
    origin=(control/'origin.json').read_bytes()
    parent=json.loads(origin)
    phase=row['phase']
    root=Path(parent['root'])
    run=root/'run'
    end=parent['started']+(7155 if phase=='drive' else 3000)
    require(phase in PHASES and path.name==phase+'-intent.json' and row['end']==end
            and row['origin']==sha256(origin).hexdigest() and parent['pid']==os.getppid()
            and run.resolve(strict=True)==run and row['script']==sha256(Path(__file__).read_bytes()).hexdigest()
            and json.loads((run/'clock').read_bytes())['genesis']==row['genesis'],'wrong heartbeat context')
    def guard():
        now=time.monotonic()
        require(os.getppid()==parent['pid'] and parent['started']<=now<end
                and not any(os.path.lexists(p/'STOP') for p in (control,control.parent,root,root.parent,run))
                and not any(os.path.lexists(control/n) for n in ('closed.json','REVOKED',phase+'-stop.json')),
                'heartbeat outside original session')
        return now
    guard()
    worker,shader=worker_for_private_network()
    kernel=run/'devnet-heartbeat.metal'
    if phase=='opening':
        with kernel.open('x') as stream:
            stream.write(shader)
    require(kernel.resolve(strict=True)==kernel and kernel.read_text()==shader,'changed heartbeat kernel')
    require((run/'nonce').resolve()==run/'nonce','redirected nonce directory')
    temp=control/(phase+'-ready.tmp')
    with open(temp,'x',opener=lambda name,flags:os.open(name,flags,0o600)) as stream:
        json.dump(dict(pid=os.getpid(),intent=pin),stream)
        stream.flush()
        os.fsync(stream.fileno())
    os.link(temp,control/(phase+'-ready.json'))
    temp.unlink()
    while not (run/'nonce/work.json').exists():
        guard()
        time.sleep(.2)
    worker.time=SimpleNamespace(monotonic=guard,sleep=time.sleep)
    seconds=math.ceil(end-guard())
    with subprocess.Popen([BINARY,kernel],stdin=subprocess.PIPE,stdout=subprocess.PIPE) as gpu:
        try:
            result=worker.drive(gpu,SimpleNamespace(dir=run/'nonce',seconds=seconds,hash_limit=1<<60,batch=1<<20))
            print(json.dumps(result),flush=True)
        finally:
            gpu.stdin.close()


if __name__=='__main__':
    main(Path(sys.argv[1]),sys.argv[2])
