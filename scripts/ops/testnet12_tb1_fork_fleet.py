"""Mac private devnet fork observation. Only disposable copies, no signing or transaction relay."""
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from contextlib import ExitStack, closing
from pathlib import Path

from devnet_verification import audit
from testnet12_tb1_post_final import next_read_daa
from testnet12_tb1_restore_fleet import (
    canonical, digest, eight_ports, inventory, load, local, require, source, store,
)
from testnet12_tb1_trial_progress import ClockLog, HEARTBEAT_INTERVAL_MS, permit, sample, staged, sync_directory

LEFT, RIGHT = range(4), range(4, 8)
ALL = range(8)


def delta(peer, tip):
    return peer.call('getVirtualChainFromBlock', dict(startHash=tip, includeAcceptedTransactionIds=True,
                                                      minConfirmationCount=None))


def verify_switch(change, short, long):
    require(len(long) == 3 and len(set([short, *long])) == 4 and
            change['removedChainBlockHashes'] == [short] and change['addedChainBlockHashes'] == long,
            'no exact switch from short to long branch')


def verified_block(block, parent):
    h, v = block['header'], block['verboseData']
    txs = block['transactions']
    require(h['hash'] == v['hash'] != parent['sink'] and v['selectedParentHash'] == parent['sink']
            and h['parentsByLevel'][0] == [parent['sink']] and h['powAlgoId'] == 8
            and h['blueScore'] == parent['blue']+1 and h['daaScore'] == parent['virtual']
            and h['timestamp'] > parent['timestamp'] and v['isChainBlock'] is True
            and len(txs) == len(v['transactionIds']) == 1 and not txs[0]['inputs']
            and txs[0]['subnetworkId'] == '01'+'00'*19, 'wrong branch or non-coinbase heartbeat')
    return h['hash']


def cut(peer, claim, labels, sink):
    dag = peer.call('getBlockDagInfo', {})
    require(dag['network'] == 'devnet-1' and dag['sink'] == sink, 'unexpected chain')
    reads = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=sorted(labels)))
    court = peer.call('getPalwCourtState', dict(claimHex=claim, sessionHex=''))
    award = peer.call('getPalwFenceSchedule', dict(view='moe3-award', key=claim))
    require(reads['available'] and reads['sink'] == sink and reads['virtualDaa'] == dag['virtualDaaScore']
            and len(reads['outpoints']) == len(labels) == 21
            and {r['outpoint'] for r in reads['outpoints']} == set(labels), 'incomplete asset read')
    require(all(x['available'] and x['found'] for x in (court, award)), 'missing paid views')
    c, a = [json.loads(x['viewJson']) for x in (court, award)]
    require(c['claimId'] == a['claim'] == claim and c['selectedBlock'] == a['selectedBlock'] == sink
            and c['winnerCourtContract'] and a['receipt'] is None, 'different claim or receipt')
    selected = peer.call('getBlock', dict(hash=sink, includeTransactions=False))['block']
    h = selected['header']
    read_daa = next_read_daa(dict(daa=h['daaScore'], virtual=dag['virtualDaaScore']))
    require(h['hash'] == sink and selected['verboseData']['isChainBlock'] is True
            and court['nowDaa'] == award['nowDaa'] == c['nowDaa'] == read_daa,
            'different read point')
    final = peer.call('getBlockDagInfo', {})
    keys = ('sink', 'virtualDaaScore', 'virtualParentHashes')
    require(all(dag[k] == final[k] for k in keys), 'unstable observation')
    return dict(dag=dag, reads=reads, court=c, award=a, header=h)


def stable_values(data):
    # The evaluation height moves with the selected view. Compare it to the read clock
    # separately. Every signed deadline, filing limit and slot counter must still match.
    contract = data['court']['winnerCourtContract']
    usage = dict(contract['paidSplitFilingUsage'])
    require(usage.pop('evaluatedAtDaa') == data['court']['nowDaa'], 'wrong filing usage height')
    return dict(coins=sorted(data['reads']['outpoints'], key=lambda r: r['outpoint']),
                contract=dict(contract, paidSplitFilingUsage=usage),
                award={k:v for k,v in data['award'].items() if k not in ('selectedBlock', 'root')})


def exercise(root, peers, ids, cfg, after, anchor, point, labels, clocks, guard, merge):
    claim = anchor['accepted']['claim']
    links = [set() for _ in ALL]
    clock = root/'run/clock'
    initial = load(clock)
    first = initial['timestampMs']
    require(initial == dict(genesis=after['genesis'], timestampMs=first, version=1), 'wrong clock')
    origin = anchor['originMs']
    stamp = first

    def wait(test, seconds, reason):
        until = time.monotonic()+seconds
        while True:
            guard()
            if test():
                return
            require(time.monotonic() < until, reason)
            time.sleep(.25)

    def topology():
        complete = True
        for i in ALL:
            connected = [x['id'] for x in peers[i].call('getConnectedPeerInfo', {})['peerInfo']]
            require(len(set(connected)) == len(connected) and set(connected) <= links[i], 'unexpected peer')
            complete &= set(connected) == links[i]
        return complete

    def connect(i, j):
        links[i].add(ids[j])
        links[j].add(ids[i])
        peers[i].call('addPeer', dict(peerAddress=dict(ip=local.HOST, port=cfg['ports'][j][0]), isPermanent=True))

    def snapshot(name, group, sink):
        guard()
        require(topology(), 'lost connection')
        data = [cut(peers[i], claim, labels, sink) for i in group]
        store(root/(name+'.json'), dict(nodes=list(group), rows=data, links=[sorted(s) for s in links]))
        require(all(stable_values(v) == stable_values(data[0]) and v['award'] == data[0]['award']
                    and v['court'] == data[0]['court'] for v in data), 'different paid views on branch')
        return stable_values(data[0])

    def tick():
        nonlocal stamp
        target = stamp+HEARTBEAT_INTERVAL_MS
        require(target+1000 < origin+100*(time.time_ns()//1_000_000-origin)
                and load(clock) == dict(initial, timestampMs=stamp), 'clock drift')
        with staged(clock, canonical(dict(initial, timestampMs=target))) as tmp:
            guard()
            os.replace(tmp, clock)
            sync_directory(clock.parent)
        stamp = target
        wait(lambda: all(c.confirmed(first, stamp) for c in clocks), 12, 'clock not confirmed by all nodes')

    def beat(group, parent, name):
        i = group[0]
        path = root/f'node-{i+1}'/'heartbeat-permit.json'
        require(topology(), 'split network changed')
        with permit(path, parent):
            tick()
            wait(lambda: peers[i].call('getBlockDagInfo', {})['sink'] != parent['sink'], 180, 'heartbeat timeout')
        sink = peers[i].call('getBlockDagInfo', {})['sink']
        wait(lambda: all(peers[n].call('getBlockDagInfo', {})['sink'] == sink for n in group),
             35, 'branch propagation timeout')
        rows = [sample(peers[n], after, [ids[b] for b in group], n-i) for n in group]
        block = peers[i].call('getBlock', dict(hash=sink, includeTransactions=True))['block']
        store(root/(name+'.json'), dict(stamp=stamp, samples=rows, block=block))
        require(verified_block(block, parent) == sink and all(r[1] and r[3] and r[2] == rows[0][2]
                and r[2]['sink'] == sink for r in rows), 'unstable branch')
        print(name, rows[0][2]['blue'], rows[0][2]['daa'], sink[:12], flush=True)
        return rows[0][2]

    require(all(sample(p, after, [ids[i]], 0)[1:] == (True, point, True) for i, p in enumerate(peers)),
            'incorrect stopped origin')
    wait(lambda: all(c.confirmed(first, first) for c in clocks), 10, 'wrong initial clock')
    baseline = snapshot('baseline', ALL, point['sink'])
    for group in (LEFT, RIGHT):
        for n in group[1:]:
            connect(n, group[0])
    wait(topology, 30, 'incomplete partition')
    print('partition ready', flush=True)
    short = beat(LEFT, point, 'short1')['sink']
    head, long = point, []
    for n in range(3):
        head = beat(RIGHT, head, 'long'+str(n+1))
        long.append(head['sink'])
    left = snapshot('left', LEFT, short)
    right = snapshot('right', RIGHT, long[-1])
    require(short not in long and left == right == baseline, 'branch collision or changed assets')
    for i in LEFT:
        connect(i+4, i)
    wait(topology, 30, 'cannot rejoin')
    def switched():
        tips = [peer.call('getBlockDagInfo', {}) for peer in peers]
        if all(row['sink'] == long[-1] for row in tips):
            return True
        if not (root/'joining.json').exists():
            store(root/'joining.json', tips)
        return False
    wait(switched, 90, 'selected tips did not converge')
    require(snapshot('joined', ALL, long[-1]) == baseline, 'assets changed on rejoin')
    results = []
    for i, peer in enumerate(peers):
        guard()
        from_common = delta(peer, point['sink'])
        require(from_common['removedChainBlockHashes'] == [] and from_common['addedChainBlockHashes'] == long,
                'unexpected selected path')
        dag = peer.call('getBlockDagInfo', {})
        known = short in dag['tipHashes'] or i in LEFT
        change = delta(peer, short) if known else None
        if known:
            verify_switch(change, short, long)
        results.append(dict(peer=ids[i], dag=dag, common=from_common, switch=change))
        store(root/f'path-{i+1}.json', results[-1])
    require(all(row['common'] == results[0]['common'] for row in results), 'different accepted histories')
    tip = None
    if merge:
        from testnet12_tb1_fork_merge import advance
        tip = advance(root, peers, point['sink'], long, short, tick, wait, topology, snapshot, baseline, delta, guard)
    merged_head = None
    if tip is not None:
        h = load(root/'merge.json')['block']['header']
        merged_head = dict(blue=h['blueScore'], daa=h['daaScore'],
                           virtual=[r['dag']['virtualDaaScore'] for r in load(root/'merged.json')['rows']])
    store(root/'observed.json', dict(mergedHead=merged_head, short=short, long=long, switched=4, selected=8, unchangedOutpoints=21,
          shortKnown=sum(row['switch'] is not None for row in results), mergeBlock=merge, mergedTip=tip, newAwards=0,
          blue=head['blue'], daa=head['daa'], virtual=[r['dag']['virtualDaaScore'] for r in results]))


def run(out):
    plan = audit(out/'verification.json', ready=True)
    profile = load(out/'source.json')
    merge = profile.get('nativeMerge', False)
    require(type(merge) is bool, 'invalid merge mode')
    require(sys.platform == 'darwin' and local.HOST == '127.0.0.1' and plan['session'] == out.name
            and len(plan['groups']['NOT_RUN']) == 46 and out.resolve(strict=True) == out
            and load(out/'verification.json') == load(out/'plan.json')
            and profile == json.loads(load(out/'plan.json')['profile'])
            and profile['scriptPin'] == digest(Path(__file__))
            and profile['limits'] == dict(heartbeat=5 if merge else 4, seconds=600, fees=0, signers=0, workers=0, paidJobs=0, awards=0)
            and profile['peers'] == [4,4] and profile['ports'] == [45300], 'invalid isolated fork plan')
    session = Path(profile['sourceDB'])
    require(session.resolve(strict=True) == session and not out.is_relative_to(session)
            and not session.is_relative_to(out) and digest(session/'run/clock') == profile['clock']
            and local.NODE not in subprocess.check_output(['ps', '-Ao', 'comm'], text=True), 'active or changed source')
    cfg, after, anchor, end, _, _, labels, _, _ = source(
        session, Path(profile['checkpoint']), profile['checkpointPin'], profile['nodeSHA'])
    require(profile['point'] == end['row'] and profile['genesis'] == after['genesis']
            and profile['native'] == anchor['source'] and digest(session/'start.json') == profile['config'],
            'different restart checkpoint')
    if merge:
        from testnet12_tb1_fork_merge import check_node
        require(profile['mergePin'] == digest(Path(__file__).with_name('testnet12_tb1_fork_merge.py')),
                'changed merge checks')
        check_node(cfg['build'], profile['nodeSHA'])
    root = out/'fork'
    root.mkdir(mode=0o700)
    logs = root/'logs'
    logs.mkdir()
    local.space(root)
    cfg = eight_ports(dict(cfg, **local.topology(root, 45300)), 45350)
    local.free_ports(cfg)
    def sources():
        return [inventory(session/f'node-{n+1}/db') for n in ALL]
    original = sources()
    store(root/'original.json', original)
    clock = root/'run/clock'
    clock.parent.mkdir()
    shutil.copyfile(session/'run/clock', clock)
    for i in ALL:
        home = root/f'node-{i+1}'
        home.mkdir()
        subprocess.run(['/bin/cp', '-cR', str(session/home.name/'db'), str(home/'db')], check=True)
        require(inventory(home/'db') == original[i], 'different clone')
    deadline = time.monotonic()+600
    active = []
    def guard():
        local.space(root)
        require(not any((p/'STOP').exists() for p in (session, out, root, clock.parent))
                and time.monotonic() < deadline and all(p.poll() is None for p in active), 'stopped or timed out')
    try:
        for i in ALL:
            guard()
            home = root/f'node-{i+1}'
            argv = local.command(root, cfg, i)
            env = dict(local.environment(home), KASPA_TEST_CLOCK_ISOLATED='1', MISAKA_PAID_DEVNET_CLOCK=str(clock),
                       MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(anchor['originMs']))
            if i in (0, 4):
                env['MISAKA_PRIVATE_HEARTBEAT_PERMIT'] = str(home/'heartbeat-permit.json')
                argv.append('--palw-heartbeat-miner-address='+cfg['heartbeatAddress'])
            with (logs/f'node-{i+1}.log').open('xb') as stream:
                active.append(subprocess.Popen(local.node_stack_prefix()+argv, cwd=home, env=env,
                     start_new_session=True, stdin=subprocess.DEVNULL, stdout=stream, stderr=subprocess.STDOUT))
        store(root/'pids.json', [p.pid for p in active])
        with ExitStack() as stack:
            clocks = [ClockLog(stack, logs/f'node-{i+1}.log') for i in ALL]
            peers = []
            for i in ALL:
                while True:
                    guard()
                    try:
                        peers.append(stack.enter_context(closing(local.peer(cfg, i))))
                        break
                    except (ConnectionError, TimeoutError):
                        time.sleep(.5)
            ids = [local.identity(peer, after) for peer in peers]
            require(len(set(ids)) == 8, 'duplicate observer')
            store(root/'peers.json', dict(ids=ids, ports=cfg['ports']))
            exercise(root, peers, ids, cfg, after, anchor, end['row'], labels, clocks, guard, merge)
    finally:
        exits, issues = local.stop_nodes(active, logs)
        original_ok = sources() == original and digest(session/'run/clock') == profile['clock']
        store(root/'stopped.json', dict(exits=exits, issues=issues, originalUnchanged=original_ok,
                                      free=shutil.disk_usage(root).free))
        print('exits', exits, flush=True)
    require(exits == [0]*8 and not issues and original_ok, 'shutdown or integrity failure')


if __name__ == '__main__':
    def interrupt(*_):
        raise InterruptedError('stop requested')
    signal.signal(signal.SIGTERM, interrupt)
    os.umask(0o077)
    run(Path(sys.argv[1]))
