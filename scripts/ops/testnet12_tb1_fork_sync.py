"""Cold recovery of an isolated fork before or after a native merge. No signer, miner, clock writer or public peer."""
from contextlib import ExitStack, closing
from pathlib import Path
import json
import os
import shutil
import signal
import subprocess
import sys
import time

from devnet_verification import audit
from testnet12_tb1_fork_fleet import ALL, cut, delta, stable_values, verified_block, verify_switch
from testnet12_tb1_fork_merge import exact_parents, merged_tip, verify_retained
from testnet12_tb1_restore_fleet import (
    digest, eight_ports, inventory, load, local, require, sample, source, store,
)

RESTORED = (0, 1, 4, 5)
NEW = (2, 3, 6, 7)


def verify_paths(peer, before, tip, short, long, merged_root=None):
    current = cut(peer, before['award']['claim'], [x['outpoint'] for x in before['reads']['outpoints']], tip)
    require(current['header'] == before['header'] and current['award'] == before['award']
            and current['court'] == before['court'] and stable_values(current) == stable_values(before),
            'recovered claim, header or inputs differ')
    dag = current['dag']
    if merged_root is not None:
        change = delta(peer, short)
        require(merged_tip(dag, tip) and change['removedChainBlockHashes'] == [short]
                and change['addedChainBlockHashes'] == long+[tip]
                and change == load(merged_root/'merged-path-1.json')['switch'], 'missing side history')
        return dict(state=current, shortKnown=True, change=change, bodies=verify_retained(peer, merged_root, tip))
    visible = short in dag['tipHashes']
    change = delta(peer, short) if visible else None
    if visible:
        verify_switch(change, short, long)
    return dict(state=current, shortKnown=visible, change=change)


def both(dag, tip, short):
    return exact_parents(dag, tip, short)


def observe(root, peers, ids, cfg, after, tip, old, check, relay):
    observed = load(old/'observed.json')
    short, long = observed['short'], observed['long']
    merged = observed['mergeBlock']
    require(type(merged) is bool and not (merged and relay), 'no manual relay after merge')
    baseline = load(old/('merged.json' if merged else 'joined.json'))['rows'][0]
    history = load(old/('merged-path-1.json' if merged else 'path-1.json'))['common']

    def complete(dag):
        return merged_tip(dag, tip) if merged else both(dag, tip, short)

    require((observed['mergedTip'] if merged else long[-1]) == tip and complete(baseline['dag']), 'different target')
    start = []
    for i, peer in enumerate(peers):
        check()
        require(not peer.call('getConnectedPeerInfo', {})['peerInfo'], 'unexpected initial peer')
        if i in RESTORED:
            row = verify_paths(peer, baseline, tip, short, long, old if merged else None)
            require(complete(row['state']['dag']), 'restart lost expected parents')
        else:
            mark = sample(peer, after, [ids[i]], 0)
            require(mark[3] and mark[2]['sink'] == after['genesis'] and mark[2]['blue'] == 0
                    and not mark[1], 'nonempty IBD receiver')
            row = dict(genesis=mark)
        start.append(row)
    store(root/'before.json', start)
    print('restored four, empty four', flush=True)
    for i in ALL[1:]:
        peers[i].call('addPeer', dict(peerAddress=dict(ip=local.HOST, port=cfg['ports'][0][0]), isPermanent=True))
    until = time.monotonic()+100
    while True:
        check()
        ready = True
        for i, peer in enumerate(peers):
            links = [p['id'] for p in peer.call('getConnectedPeerInfo', {})['peerInfo']]
            expected = set(ids[1:] if i == 0 else ids[:1])
            require(len(links) == len(set(links)) and set(links) <= expected, 'unexpected IBD peer')
            ready &= set(links) == expected and peer.call('getBlockDagInfo', {})['sink'] == tip
        if ready:
            break
        require(time.monotonic() < until, 'selected branch sync timeout')
        time.sleep(1)
    print('eight selected tips', flush=True)
    until = time.monotonic()+30
    while not all(complete(p.call('getBlockDagInfo', {})) for p in peers):
        check()
        if time.monotonic() > until:
            break
        time.sleep(1)
    initial = [p.call('getBlockDagInfo', {}) for p in peers]
    store(root/'unassisted.json', initial)
    if relay and not all(both(d, tip, short) for d in initial):
        require(all(both(initial[i], tip, short) for i in RESTORED)
                and all(initial[i]['sink'] == tip and initial[i]['tipHashes'] == [tip]
                        and initial[i]['virtualParentHashes'] == [tip] for i in NEW),
                'unexpected tips before replay')
        for i in NEW[1:]:
            peers[i].call('addPeer', dict(peerAddress=dict(ip=local.HOST, port=cfg['ports'][NEW[0]][0]),
                                          isPermanent=True))

        def connected():
            complete = True
            for i in ALL:
                expected = set(ids[1:] if i == 0 else ids[:1])
                if i in NEW:
                    expected.update(ids[j] for j in (NEW[1:] if i == NEW[0] else NEW[:1]))
                actual = [x['id'] for x in peers[i].call('getConnectedPeerInfo', {})['peerInfo']]
                require(len(actual) == len(set(actual)) and set(actual) <= expected, 'unexpected replay links')
                complete &= set(actual) == expected
            return complete

        until = time.monotonic()+20
        while not connected():
            check()
            require(time.monotonic() < until, 'incomplete replay links')
            time.sleep(.3)
        check()
        parent = load(old.parent/'source.json')['point']
        block = load(old/'short1.json')['block']
        require(verified_block(block, parent) == short and block['verboseData']['blockKind'] == 'LEGACY_HEARTBEAT'
                and all(peers[i].call('getBlockDagInfo', {})['tipHashes'] == [tip] for i in NEW),
                'wrong retained block or side branch already learned')
        reply = peers[NEW[0]].call('submitBlock', dict(block=block, allowNonDAABlocks=False))
        store(root/'delivery.json', dict(hash=short, recipient=ids[NEW[0]], response=reply))
        require(reply['report']['type'] == 'success', 'normal side block relay rejected')
        until = time.monotonic()+30
        while not all(both(peers[i].call('getBlockDagInfo', {}), tip, short) for i in NEW):
            check()
            if time.monotonic() > until:
                break
            time.sleep(.5)
        require(connected(), 'replay peers disconnected')
    rows = []
    for i, peer in enumerate(peers):
        check()
        status = peer.call('getPalwNodeStatus', {})
        info = peer.call('getInfo', {})
        require(info['p2pId'] == ids[i] and info['isSynced'] and info['isUtxoIndexed']
                and status['genesisHash'] == after['genesis'] and status['pruningImportStable']
                and status['importSessionPhase'] in ('legacy-stable', 'idle')
                and all(status[k] == after[k] for k in ('consensusParamsId', 'consensusScheduleId')),
                'wrong recovered state')
        row = verify_paths(peer, baseline, tip, short, long, old if merged else None)
        row.update(peer=ids[i], info=info, history=delta(peer, load(old.parent/'source.json')['point']['sink']))
        store(root/f'peer-{i+1}.json', row)
        require(row['history'] == history, 'different accepted transactions')
        rows.append(row)
    tips = [complete(r['state']['dag']) for r in rows]
    store(root/'result.json', dict(selected=8, restored=4, fresh=4, bothTips=None if merged else tips,
          mergedBodies=tips if merged else None, delivery=(root/'delivery.json').exists(),
          selectedBlue=baseline['header']['blueScore'], selectedDaa=baseline['header']['daaScore'],
          inputs=21, claim=baseline['court']['claimId'], receipt=baseline['award']['receipt']))
    require(all(tips), 'incomplete fork recovery')


def run(out):
    plan = audit(out/'verification.json', ready=True)
    profile = load(out/'source.json')
    require(sys.platform == 'darwin' and local.HOST == '127.0.0.1' and plan['session'] == out.name
            and len(plan['groups']['NOT_RUN']) == 46 and out.resolve(strict=True) == out
            and load(out/'verification.json') == load(out/'plan.json')
            and profile == json.loads(load(out/'plan.json')['profile'])
            and profile['scriptPin'] == digest(Path(__file__))
            and profile['limits'] == dict(heartbeat=0, seconds=300, fees=0, signers=0, workers=0, paidJobs=0, awards=0)
            and profile['peers'] == [4,4] and profile['ports'] == [45400], 'invalid isolated sync plan')
    session = Path(profile['sourceDB'])
    prior = Path(profile['forkSession'])
    old = prior/'fork'
    from testnet12_tb1_fork_plan import seal
    observed = load(old/'observed.json')
    if observed['mergeBlock']:
        require(profile.get('mergePin') == digest(Path(__file__).with_name('testnet12_tb1_fork_merge.py')),
                'changed merge checks')
    require(prior.resolve(strict=True) == prior and prior.parent == out.parent and prior != out
            and session.resolve(strict=True) == session and not out.is_relative_to(session)
            and not session.is_relative_to(out) and digest(old/'run/clock') == profile['forkClock']
            and digest(prior/'files.sha256') == profile['forkPin'] == seal(prior)
            and audit(prior/'verification.json', close=True)['session'] == prior.name
            and load(old/'stopped.json')['exits'] == [0]*8 and load(old/'stopped.json')['originalUnchanged']
            and local.NODE not in subprocess.check_output(['ps', '-Ao', 'comm'], text=True), 'active or changed source')
    cfg, after, anchor, end, _, _, _, _, _ = source(
        session, Path(profile['checkpoint']), profile['checkpointPin'], profile['nodeSHA'])
    require(profile['point'] == end['row'] and profile['genesis'] == after['genesis']
            and profile['native'] == anchor['source'] and digest(session/'start.json') == profile['config']
            and profile.get('mergedHistory', False) is observed['mergeBlock']
            and profile['forkTip'] == (observed.get('mergedTip') or observed['long'][-1]), 'different checkpoint')
    root = out/'sync'
    root.mkdir(mode=0o700)
    logs = root/'logs'
    logs.mkdir()
    local.space(root)
    cfg = eight_ports(dict(cfg, **local.topology(root, 45400)), 45450)
    local.free_ports(cfg)

    def sources():
        return [inventory(old/f'node-{n+1}/db') for n in ALL]

    original = sources()
    require(original == profile['original'], 'different source DB')
    store(root/'original.json', original)
    clock = root/'run/clock'
    clock.parent.mkdir()
    shutil.copyfile(old/'run/clock', clock)
    clock.chmod(0o400)
    for i in ALL:
        home = root/f'node-{i+1}'
        home.mkdir()
        if i in RESTORED:
            subprocess.run(['/bin/cp', '-cR', str(old/home.name/'db'), str(home/'db')], check=True)
            require(inventory(home/'db') == original[i], 'different clone')
    deadline = time.monotonic()+300
    active = []

    def guard():
        local.space(root)
        require(not any((p/'STOP').exists() for p in (session, prior, out, root, clock.parent))
                and time.monotonic() < deadline and all(p.poll() is None for p in active), 'stopped or timed out')

    relay = profile.get('relaySingleHeartbeat', False)
    require(type(relay) is bool, 'invalid replay mode')
    try:
        for i in ALL:
            guard()
            home = root/f'node-{i+1}'
            env = dict(local.environment(home), KASPA_TEST_CLOCK_ISOLATED='1', MISAKA_PAID_DEVNET_CLOCK=str(clock),
                       MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(anchor['originMs']))
            argv = local.node_stack_prefix()+local.command(root, cfg, i)
            with (logs/f'node-{i+1}.log').open('xb') as stream:
                active.append(subprocess.Popen(argv, cwd=home, env=env, start_new_session=True,
                                               stdin=subprocess.DEVNULL, stdout=stream, stderr=subprocess.STDOUT))
        store(root/'pids.json', [p.pid for p in active])
        with ExitStack() as stack:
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
            observe(root, peers, ids, cfg, after, profile['forkTip'], old, guard, relay)
    finally:
        exits, issues = local.stop_nodes(active, logs)
        original_ok = sources() == original and digest(old/'run/clock') == digest(clock) == profile['forkClock']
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
