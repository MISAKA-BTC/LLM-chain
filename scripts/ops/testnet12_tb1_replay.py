"""Read-only isolated Final replay. No signer, miner, public peer or clock advance."""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

from devnet_verification import audit
from palw_macos_node_samples import Darwin
from testnet12_tb1_fork_fleet import cut, stable_values
from testnet12_tb1_replay_metrics import body, history, metrics, resolution_result, result, summary, usage
from testnet12_tb1_replay_plan import ALL, CONTROL, LIMITS, RESTART, RESTORED, pins, plan
from testnet12_tb1_restore_fleet import (
    digest, eight_ports, inventory, load, local, require, source, store,
)


def preflight(out):
    ledger = audit(out/'verification.json', ready=True)
    p = load(out/'source.json')
    require(sys.platform == 'darwin' and local.HOST == '127.0.0.1' and out == out.resolve(strict=True)
            and ledger['session']==out.name and len(ledger['groups']['NOT_RUN'])==46
            and load(out/'verification.json') == load(out/'plan.json') == plan(out.name,p)
            and type(p['interruptResolution']) is bool and p['limits']==LIMITS and p['ports']==[45500] and p['scripts']==pins()
            and p['controls']==list(CONTROL) and p['restart']==list(RESTART) and p['restored']==list(RESTORED)
            and Path(p['driver']).resolve()==Path(__file__).resolve() and digest(Path(__file__))==p['scriptPin'],
            'wrong replay plan')
    origin = Path(p['sourceLedger'])
    session = Path(p['sourceDB'])
    checkpoint = Path(p['checkpoint'])
    require(out.parent==origin.parent.parent and checkpoint.parent==origin.parent
            and origin.parent != out and audit(origin,close=True)['session']==origin.parent.name
            and digest(origin)==p['sourceLedgerSHA'] and session.resolve(strict=True)==session
            and not out.is_relative_to(session) and not session.is_relative_to(out)
            and digest(session/'run/clock')==p['clock'] and digest(session/'start.json')==p['config']
            and local.NODE not in subprocess.check_output(['ps','-Ao','comm'],text=True),
            'changed or active source')
    cfg, after, anchor, end, _, _, labels, _, _ = source(session, checkpoint, p['checkpointPin'], p['nodeSHA'])
    original = json.loads(load(origin)['profile'])
    outputs = cfg['build']['outputs']
    require(original['DB']==str(session) and original['binaries']==p['binaries']
            and set(outputs)=={local.NODE,'misaka'} and all(p['binaries'][k]==v for k,v in outputs.items()),
            'changed build or checkpoint inventory')
    require(p['point']==end['row'] and p['native']==anchor['source'] and p['genesis']==after['genesis']
            and p['nodeSHA']==outputs[local.NODE]['sha256'], 'changed replay source')
    return session, cfg, after, anchor, labels, p


def run(out):
    session, cfg, after, anchor, labels, profile = preflight(out)
    resolution = profile['interruptResolution']
    darwin = Darwin()
    published = {}
    root = out/'replay'
    logs = root/'logs'
    logs.mkdir(parents=True)
    local.space(root)
    cfg = eight_ports(dict(cfg, **local.topology(root,45500)),45550)
    local.free_ports(cfg)
    clock = root/'run/clock'
    clock.parent.mkdir()
    shutil.copyfile(session/'run/clock', clock)
    clock.chmod(0o400)

    def folder(i):
        return root/f'node-{i+1}'

    def sources():
        return [inventory(session/folder(i).name/'db') for i in ALL]

    original = sources()
    store(root/'original.json',original)
    for i in ALL:
        folder(i).mkdir()
        if i in RESTORED:
            subprocess.run(['/bin/cp','-cR',str(session/folder(i).name/'db'),str(folder(i)/'db')],check=True)
            require(inventory(folder(i)/'db')==original[i], 'different cloned DB')
    until = time.monotonic()+LIMITS['seconds']
    procs, peers, ids, stopping = {}, {}, {}, set()
    genesis = after['genesis']
    tip = profile['point']['sink']
    claim = anchor['accepted']['claim']

    def guard():
        local.space(root)
        require(not any((d/'STOP').exists() for d in (out,session,root,clock.parent))
                and time.monotonic()<until and all(i in stopping or proc.poll() is None for i,proc in procs.items()),
                'stopped or timed out')

    def launch(i, phase):
        guard()
        home = folder(i)
        env = dict(local.environment(home), KASPA_TEST_CLOCK_ISOLATED='1', MISAKA_PAID_DEVNET_CLOCK=str(clock),
                   MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(anchor['originMs']))
        argv = local.node_stack_prefix()+local.command(root,cfg,i)
        require(('--archival' in argv)==(i%2==0) and '--outpeers=0' in argv and '--nodnsseed' in argv,
                'different storage or connection mode')
        with (logs/f'{phase}-{i+1}.log').open('xb') as log:
            procs[i] = subprocess.Popen(argv, cwd=home, env=env, start_new_session=True,
                                        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        published[i] = time.time_ns()
        stopping.discard(i)
        store(root/f'{phase}-{i+1}.json',dict(pid=procs[i].pid,archival=i%2==0,argv=argv))

    def links(i):
        return [v['id'] for v in peers[i].call('getConnectedPeerInfo',{})['peerInfo']]

    def attach(i):
        while True:
            guard()
            try:
                peers[i] = local.peer(cfg,i)
                break
            except (ConnectionError,TimeoutError):
                time.sleep(.2)
        ids[i] = local.identity(peers[i],after)
        require(len(set(ids.values()))==len(ids) and not links(i), 'unexpected participant')

    def connect(i):
        guard()
        peers[i].call('addPeer',dict(peerAddress=dict(ip=local.HOST,port=cfg['ports'][0][0]),isPermanent=False))

    def sample(i):
        guard()
        row = metrics(peers[i],procs[i].pid)
        exe = Path(cfg['build']['directory'])/'bin'/local.NODE
        row['os'] = usage(darwin,procs[i].pid,exe,published[i])
        return row

    def state(i):
        guard()
        row = cut(peers[i],claim,labels,tip)
        require(row['dag']['virtualParentHashes']==row['dag']['tipHashes']==[tip], 'different tips')
        return row

    def first_pass(chain,expected,baseline):
        traces = {i:[sample(i)] for i in RESTART}
        for i in RESTART:
            connect(i)
        while len(stopping)<len(RESTART):
            for i in RESTART:
                if i in stopping:
                    continue
                row = sample(i)
                traces[i].append(row)
                count = row['counters']['nodeBodiesProcessedCount']-traces[i][0]['counters']['nodeBodiesProcessedCount']
                if count >= (len(chain) if resolution else max(1,len(chain)//8)):
                    applied = row['counters']['nodeChainBlocksProcessedCount']
                    require((count==len(chain) and 0<applied<count if resolution else count<len(chain))
                            and links(i)==[ids[0]], 'missed interruption window')
                    peers.pop(i).close()
                    procs[i].send_signal(signal.SIGINT)
                    stopping.add(i)
                    print('interrupt',i+1,count,flush=True)
                    store(root/f'interrupt-{i+1}.json',dict(samples=traces[i],peer=ids[i],bodies=count,applied=applied))
            require(all(len(rows)<1000 for rows in traces.values()), 'missing in-flight body count')
            time.sleep(.03)
        for i in RESTART:
            code = procs[i].wait(timeout=60)
            require(code==0,'unclean mid-import shutdown')
            store(root/f'closed-{i+1}.json',dict(pid=procs[i].pid,exit=code,db=inventory(folder(i)/'db')))
        while set(links(0)).intersection(ids[i] for i in RESTART):
            guard()
            time.sleep(.15)
        for i in RESTART:
            require(inventory(folder(i)/'db')==load(root/f'closed-{i+1}.json')['db'],'changed stopped DB')
            launch(i,'restart')
        for i in RESTART:
            attach(i)
        counts = {}
        for i in RESTART:
            saved = []
            missing = []
            for h in chain:
                guard()
                value = body(peers[i],h)
                if value is None:
                    missing.append(h)
                else:
                    require(not missing and value==body(peers[0],h), 'wrong or discontinuous body prefix')
                    saved.append([h,value])
            dag = peers[i].call('getBlockDagInfo',{})
            require(not links(i),'connected before persistence check')
            at_open = sample(i)
            store(root/f'reopened-{i+1}.json',dict(peer=ids[i],dag=dag,retained=saved,missing=missing,metrics=at_open))
            require(saved and dag['sink']==saved[-1][0], 'retained prefix not applied at restart')
            selected = history(peers[i],genesis,dag['sink'])
            require(selected['hashes']==chain[:len(saved)] and selected['accepted']==expected['accepted'][:len(saved)],
                    'restarted history differs before reconnect')
            if resolution:
                offline = state(i)
                require(not missing and all(offline[k]==baseline[k] for k in ('header','court','award'))
                        and stable_values(offline)==stable_values(baseline) and not links(i),
                        'incomplete offline resolution or different balances')
                store(root/f'offline-{i+1}.json',dict(state=offline,selected=selected))
            else:
                require(missing, 'shutdown drained all bodies')
            counts[i] = len(saved)
            print('isolated restart',i+1,len(saved),len(missing),flush=True)
        return counts

    try:
        for i in ALL:
            launch(i,'initial')
        for i in ALL:
            attach(i)
        before = [state(i) if i in RESTORED else peers[i].call('getBlockDagInfo',{}) for i in ALL]
        require(all(before[i]['sink']==genesis and before[i]['tipHashes']==[genesis] for i in CONTROL+RESTART),
                'receiver not at genesis')
        store(root/'before.json',dict(ids=list(ids.values()),states=before))
        baseline = before[0]
        reference = history(peers[0],genesis,tip)
        chain = reference['hashes']
        require(len(chain)>8,'history too short for interruption')
        store(root/'selected.json',reference)
        print('target',len(chain),flush=True)
        for i in RESTORED[1:]:
            connect(i)
        retained = first_pass(chain,reference,baseline)
        traces = {i:[sample(i)] for i in CONTROL+RESTART}
        for i in CONTROL+RESTART:
            connect(i)
        done = set()
        while len(done)<len(traces):
            for i in traces:
                if i in done:
                    continue
                traces[i].append(sample(i))
                if peers[i].call('getBlockDagInfo',{})['sink']==tip and peers[i].call('getInfo',{})['isSynced']:
                    traces[i].append(sample(i))
                    done.add(i)
                    store(root/f'progress-{i+1}.json',traces[i])
            time.sleep(.05)
        store(root/'peers.json',dict(ids=[ids[i] for i in ALL], ports=cfg['ports']))
        for i in ALL:
            require(sorted(links(i))==sorted([ids[n] for n in ALL[1:]] if i==0 else [ids[0]]),'wrong topology')
            info = peers[i].call('getInfo',{})
            status = peers[i].call('getPalwNodeStatus',{})
            row = state(i)
            selected = history(peers[i],genesis,tip)
            store(root/f'final-{i+1}.json',dict(state=row,history=selected,info=info,status=status))
            require(local.identity(peers[i],after)==ids[i] and info['isSynced'] and status['pruningImportStable']
                    and status['importSessionPhase'] in ('legacy-stable','idle') and selected==reference
                    and all(row[k]==baseline[k] for k in ('header','court','award'))
                    and stable_values(row)==stable_values(baseline), 'different final history or ledger')
        print('verified all selected histories, 21 inputs, court and award',flush=True)
        results = {}
        for i,rows in traces.items():
            restarted = i in RESTART
            first = (logs/f'initial-{i+1}.log').read_text()
            last = (logs/f'restart-{i+1}.log').read_text() if restarted else first
            stats = summary(rows)
            if resolution and restarted:
                check = resolution_result(first,last,len(chain),load(root/f'interrupt-{i+1}.json'),
                                          load(root/f'reopened-{i+1}.json'),stats)
            else:
                check = result(first if restarted else None,last,len(chain),retained.get(i,0),
                               stats['delta']['nodeBodiesProcessedCount'])
            results[i+1] = dict(archival=i%2==0, metrics=stats, replay=check)
        store(root/'result.json',results)
    finally:
        exits, issues = local.stop_nodes(list(procs.values()),logs)
        original_ok = sources()==original and digest(session/'run/clock')==digest(clock)==profile['clock']
        store(root/'stopped.json',dict(exits=exits,issues=issues,originalUnchanged=original_ok,
              free=shutil.disk_usage(root).free))
        print('exits',exits,flush=True)
        for peer in peers.values():
            peer.close()
    require(exits==[0]*8 and not issues and original_ok, 'shutdown or integrity failure')


if __name__=='__main__':
    def interrupt(*_):
        raise InterruptedError('stop requested')
    signal.signal(signal.SIGTERM, interrupt)
    os.umask(0o077)
    run(Path(sys.argv[1]))
