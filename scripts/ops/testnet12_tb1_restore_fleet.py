"""Local macOS archival restart and genesis IBD on disposable APFS copies.

The original isolated session must be stopped. Never operate a holder, miner,
wallet, heartbeat or RPC outside loopback. Requires a new 46-case ledger.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import file_digest
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

from devnet_verification import audit
from paid_devnet_resume import read_view
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_runtime import eight_ports
from testnet12_tb1_claim_fleet import check_winner, post_final_notice, same
from testnet12_tb1_first_balances import compare as compare_balances
from testnet12_tb1_first_fees import allocation, audit as fees
from paid_model_admission_fleet import expected_ids, inspect_fleet, PaidPeerRpc, summarize, verdict
from testnet12_tb1_post_final import ORDER, canonical, compare, load, next_read_daa, reference
from testnet12_tb1_trial_progress import sample
import testnet12_tb1_trial_local as local


def digest(file):
    with file.open('rb') as stream:
        return file_digest(stream, 'sha256').hexdigest()


def store(path, data):
    with path.open('xb') as stream:
        stream.write(canonical(data)+b'\n')


def inventory(folder):
    require(folder.is_dir() and folder.resolve(strict=True) == folder, 'invalid stopped DB')
    entries = {}
    for path in sorted(folder.rglob('*')):
        require(not path.is_symlink() and (path.is_file() or path.is_dir()), 'unsafe DB entry')
        if path.is_file():
            entries[str(path.relative_to(folder))] = digest(path)
    require(entries, 'empty source DB')
    return entries


def source(session, checkpoint, pin, node_sha256):
    anchor, end, _, bodies, inputs = reference(session, checkpoint, pin)
    require(load(session/'runtime/stopped.json') == dict(exits=[0]*8, issues=[]), 'fleet shutdown unconfirmed')
    require(anchor['jobCount'] == 1 and anchor['binaries'][local.NODE] == node_sha256,
            'different paid session or unpinned executable')
    cfg = load(session/'start.json')
    after = load(session/'after.json')
    wire = (session/'paid-genesis-v2.borsh').read_bytes()
    require(after['network'] == 'devnet-1' and after['build']['privateIntegrationClock'] is True
            and after['genesis'] == anchor['accepted']['genesis']
            and cfg == local.description(session, cfg['build'], cfg['portBase'], wire, after)
            and cfg['build'] == local.binaries(Path(cfg['build']['directory']))
            and cfg['build']['commit'] == anchor['source']
            and {k: v['sha256'] for k, v in cfg['build']['outputs'].items()} == anchor['binaries']
            and digest(session/'generation.json') == cfg['extra'][2], 'unverified isolated build or configuration')
    key = wire[local.holders.PLAN_START:local.holders.PLAN_START + local.holders.PLAN_LEN].hex()
    _, _, grants, coins = allocation(session, anchor)
    labels = {f'{txid}:{i}': v['label'] for (txid, i), v in grants.items()}
    original = {f'{txid}:{i}': v for (txid, i), v in coins.items()}
    require(len(original) == 21 and len(inputs) == 16 and inputs <= labels.keys(), 'different input set')
    return cfg, after, anchor, end, sorted(inputs), key, labels, original, post_final_notice(session, anchor, bodies)


def capture(peer, anchor, inputs, committee_key, addresses):
    proof = anchor['accepted']
    claim = proof['claim']
    state = dict(committee=read_view(peer, 'tb1-committee', committee_key))
    for view in ('claim-lifecycle', 'claim-budget', 'moe3-award'):
        state[view] = peer.call('getPalwFenceSchedule', dict(view=view, key=claim))
    reads = {
        'getPalwClaimDetail': dict(claimHex=claim),
        'getPalwKernelClaim': dict(claimId=claim),
        'getPalwKernelFinals': dict(limit=20),
        'getPalwRewardVesting': dict(claimId='', bond='', payoutAddress='', limit=100, after='', execAfter=''),
        'getPalwSettlement': dict(daaScore=proof['daa']),
        'getCoinSupply': {},
        'getUtxosByAddresses': dict(addresses=addresses),
        'getPalwAcceptanceReads': dict(reserveBlocks=[], outpoints=inputs),
    }
    state.update({name: peer.call(name, request) for name, request in reads.items()})
    court = peer.call('getPalwCourtState', dict(claimHex=claim, sessionHex=''))
    chain = peer.call('getVirtualChainFromBlock', dict(startHash=proof['accepted']['EXEC']['parent'],
                                                       includeAcceptedTransactionIds=True, minConfirmationCount=None))
    blocks = [peer.call('getBlock', dict(hash=proof['accepted'][stage][field], includeTransactions=True))['block']
              for stage in ORDER for field in ('parent', 'acceptingBlock')]
    rows = peer.call('getPalwStateProof', dict(blockHash=anchor['selected'], collection='kernel-aux-v32'))
    vesting = peer.call('getPalwVesting', dict(bond='', payoutAddress='', claimId=claim, limit=1, after=''))
    return dict(state=state, chain=chain, blocks=blocks, court=court), dict(proof=rows, vesting=vesting)


def run(session, output, mode, base, verified, *, inspect_source=False):
    cfg, after, anchor, end, inputs, key, labels, _, _ = verified
    root = output/mode
    root.mkdir(mode=0o700)
    logs = root/'logs'
    logs.mkdir()
    local.space(root)
    cfg = eight_ports(dict(cfg, **local.topology(root, base)), base+50)
    local.free_ports(cfg)
    require(local.HOST == '127.0.0.1' and mode in ('restart', 'sync'), 'only isolated recovery')
    require(local.NODE not in subprocess.check_output(['ps', '-Ao', 'comm'], text=True), 'active paid node')

    def sources():
        return [inventory(session/f'node-{n}/db') for n in range(1, 9)]

    originals = sources()
    store(root/'original.json', originals)
    clock = root/'run/clock'
    clock.parent.mkdir()
    shutil.copyfile(session/'run/clock', clock)
    clock.chmod(0o400)
    origin = anchor['originMs']
    count = 8 if mode == 'restart' else 4
    for i in range(count):
        home = root/f'node-{i+1}'
        home.mkdir()
        if mode == 'restart' or i == 0:
            source_db = session/home.name/'db'
            subprocess.run(['/bin/cp', '-cR', str(source_db), str(home/'db')], check=True)
            require(inventory(home/'db') == originals[i], 'changed APFS clone')
    files = ('paid-genesis-v2.borsh', 'generation.json', 'economics.json')
    store(root/'run.json', dict(mode=mode, genesis=after['genesis'], clock=digest(clock), origin=origin,
          ports=cfg['ports'][:count], build=cfg['build'], signers=0, heartbeat=False,
          free=shutil.disk_usage(root).free, profile={name: digest(session/name) for name in files}))
    active = []
    deadline = time.monotonic()+240

    def guard():
        local.space(root)
        require(not any((d/'STOP').exists() for d in (session, output, root))
                and time.monotonic() < deadline, 'stopped or recovery timeout')
        require(all(p.poll() is None for p in active), 'recovery node exited')

    def snap(i):
        guard()
        peer = peers[i]
        roster, index = ([ids[i]], 0) if mode == 'restart' else (ids, i)
        before = sample(peer, after, roster, index)
        require(before[3] and before[1] and before[2] == end['row'], 'moved recovery tip')
        data, opening = capture(peer, anchor, inputs, key, cfg['addresses'])
        all_coins = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=sorted(labels)))
        if inspect_source:
            from testnet12_tb1_producer_snapshot import status_row
            status = status_row(peer, after, ids[i])
            store(root/f'producer-{i+1}.json',dict(status, sink=end['row']['sink']))
            require(status['state'] in ('off', 'disabled', 'stopped')
                    and not any(status[k] for k in ('draws', 'networkLost', 'producedBlocks', 'receiptBlocks')),
                    'unexpected live producer on recovery node')
        require(before == sample(peer, after, roster, index), 'changed during read')
        store(root/f'funding-{i+1}.json', dict(peer=ids[i], mark=before, reads=all_coins))
        store(root/f'opening-{i+1}.json', opening)
        store(root/f'snapshot-{i+1}.json', dict(data, peer=ids[i], mark=before))

    try:
        for i in range(count):
            guard()
            home = root/f'node-{i+1}'
            argv = local.command(root, cfg, i)
            env = dict(local.environment(home), KASPA_TEST_CLOCK_ISOLATED='1',
                       MISAKA_PAID_DEVNET_CLOCK=str(clock), MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(origin))
            with (logs/f'node-{i+1}.log').open('xb') as stream:
                active.append(subprocess.Popen(local.node_stack_prefix()+argv, cwd=home, env=env,
                    start_new_session=True, stdin=subprocess.DEVNULL, stdout=stream, stderr=subprocess.STDOUT))
        store(root/'pids.json', [p.pid for p in active])
        with ExitStack() as stack:
            peers = []
            for i in range(count):
                while True:
                    guard()
                    try:
                        peers.append(stack.enter_context(closing(local.peer(cfg, i))))
                        break
                    except (ConnectionError, TimeoutError):
                        time.sleep(.5)
            ids = [local.identity(peer, after) for peer in peers]
            require(len(set(ids)) == count, 'duplicate observer')
            before = [sample(peer, after, [ids[i]], 0) for i, peer in enumerate(peers)]
            store(root/'before.json', dict(ids=ids, samples=before))
            for i, mark in enumerate(before):
                initial = end['row'] if mode == 'restart' or not i else None
                require(mark[3] and (mark[2] == initial if initial else
                        mark[2]['sink'] == after['genesis'] and mark[2]['blue'] == 0 and not mark[1]),
                        'wrong recovered tip or receiver not empty')
            print(mode, 'before', [mark[2]['blue'] for mark in before], flush=True)
            if mode == 'sync':
                for peer in peers[1:]:
                    peer.call('addPeer', dict(peerAddress=dict(ip=local.HOST, port=cfg['ports'][0][0]),
                                              isPermanent=True))
                while True:
                    guard()
                    tips = [p.call('getBlockDagInfo', {}) for p in peers]
                    if all(t['virtualParentHashes'] == [anchor['selected']] == [t['sink']] for t in tips):
                        synced = [sample(p, after, ids, i) for i, p in enumerate(peers)]
                        if all(m[1] and m[3] and m[2] == end['row'] for m in synced):
                            store(root/'synced.json', synced)
                            break
                    time.sleep(1)
            if inspect_source:
                from testnet12_tb1_source_probe import capture as source_capture
                i = 0 if mode == 'restart' else 1
                roster = [ids[0]] if mode == 'restart' else ids
                source_capture(root, cfg, anchor, peers[i], roster, i, end['row'], store)
                guard()
            snap(0)
            with ThreadPoolExecutor(3) as pool:
                list(pool.map(snap, range(1, count)))
            catalog = Path(__file__).resolve().parents[2]/'docs/evidence/palw/devnet-seven-1216/assets.json'
            models = [a['classId'] for a in json.loads(catalog.read_bytes())['classes']]
            readers = [stack.enter_context(closing(PaidPeerRpc(local.HOST, cfg['ports'][i][2], timeout=6)))
                       for i in range(count)]
            admissions = inspect_fleet(readers, anchor['selected'], models, after)
            require(admissions['observerCount'] == count and admissions['point']['block'] == anchor['selected']
                    and [node['peer'] for node in admissions['identity']['nodes']] == ids, 'wrong model observers')
            store(root/'admissions.json', dict(admissions, catalogSha256=digest(catalog)))
            guard()
            print(mode, 'observed', count, 'at', end['row']['blue'], flush=True)
    finally:
        exits, issues = local.stop_nodes(active, logs)
        stop = dict(exits=exits, issues=issues, originalUnchanged=sources() == originals,
                    clockUnchanged=digest(clock) == digest(session/'run/clock'), free=shutil.disk_usage(root).free)
        store(root/'stopped.json', stop)
        print(mode, 'exits', exits, flush=True)
    require(exits == [0]*count and not issues and stop['originalUnchanged'] and stop['clockUnchanged'],
            'incomplete shutdown or changed original')


def registration_state(observed, ids, row, genesis, models):
    """Validate the complete observation before comparing groups of different size."""
    count = len(ids)
    nodes = observed['identity']['nodes']
    expected = dict(block=row['sink'], daa=row['daa'], virtualDaa=row['virtual'], nowDaa=next_read_daa(row))
    require(count in (4, 8) and len(set(ids)) == count and all(type(k) is str and k for k in ids)
            and same(observed['observerCount'], count) and [n['peer'] for n in nodes] == ids
            and same(observed['point'], expected), 'different admission identities or cut')
    checkpoint = observed['identity']['checkpoint']
    for k, v in dict(block=row['sink'], daa=row['daa'], blue=row['blue'], genesis=genesis,
                     parent=row['parent'], parentStateRoot=row['parentRoot']).items():
        require(same(checkpoint[k], v), 'different admission checkpoint')
    for node in nodes:
        for k, v in dict(sink=row['sink'], selectedDaa=row['daa'], genesis=genesis, virtualDaa=row['virtual'],
                         params=checkpoint['params'], schedule=checkpoint['schedule'], importEpoch=0).items():
            require(same(node[k], v), 'different admission node')
    committees = observed['committees']
    require(len(committees) == count and all(same(c, committees[0]) and c['status'] == 'observed'
            for c in committees), 'missing or different committee')
    require(set(observed['models']) == set(expected_ids(models)), 'different admission model set')
    readings = {}
    for model, item in observed['models'].items():
        reg, admission = item['registration'], item['admission']
        require(reg['status'] in ('observed', 'missing_class') and admission['status'] == 'observed'
                and admission['model']['model'] == model, 'unavailable model read')
        state = verdict(reg, admission, committees[0])
        require(state in ('recovery_only', 'missing_class', 'committee_inactive', 'no_effective_vote',
                          'effective_no', 'not_authorized', 'authorized'), 'inconsistent registration')
        readings[model] = [dict(status=state, registration=reg, admission=admission)]
    summary = summarize(readings, committees)
    require(all(same(observed[k], v) for k, v in summary.items()), 'inconsistent model summary')
    return dict(summary, committee=committees[0], checkpoint=checkpoint, point=expected)


def references(output, verified):
    _, _, anchor, end, inputs, _, labels, coins, post = verified
    balances, contracts, admissions = [], [], []
    for mode, count in [('restart', 8), ('sync', 4)]:
        root = output/mode
        ids = load(root/'before.json')['ids']
        readings = []
        for i in range(1, count+1):
            data = load(root/f'snapshot-{i}.json')
            coin = load(root/f'funding-{i}.json')
            require(coin['peer'] == data['peer'] == ids[i-1] and same(coin['mark'], data['mark'])
                    and coin['mark'][1] is True, 'different funding point')
            readings.append([data['mark'], data['court'], data['state']['moe3-award']])
        for first in range(0, count, 4):
            samples = [load(root/f'funding-{i}.json') for i in range(first+1, first+5)]
            balances.append(compare_balances(end['row'], labels, coins, set(inputs), ids[first:first+4], samples))
        contracts.extend(readings)
        observed = load(root/'admissions.json')
        catalog = Path(__file__).resolve().parents[2]/'docs/evidence/palw/devnet-seven-1216/assets.json'
        require(observed['catalogSha256'] == digest(catalog), 'changed model catalog')
        models = [a['classId'] for a in json.loads(catalog.read_bytes())['classes']]
        admissions.append(registration_state(observed, ids, end['row'], anchor['accepted']['genesis'], models))
    require(all(same(item, balances[0]) for item in balances) and same(*admissions),
            'cross-fleet balance or admission mismatch')
    proof = anchor['accepted']
    require(all(same(r[1:], contracts[0][1:]) for r in contracts), 'recovered Court or award differs')
    winner = check_winner(dict(rows=contracts[:8], peers=load(output/'restart/before.json')['ids'],
                               claim=proof['claim'], genesis=proof['genesis']),
                          load(output/'restart/before.json')['ids'], proof, end['row'], post=post)
    return dict(balanceGroups=len(balances), perGroup=balances[0], winner=winner,
                registered=admissions[0]['registeredCount'], paidAdmissions=admissions[0]['paidAdmissionCount'],
                receiptPresent=winner['receiptPresent'], reads=len(contracts))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--digest', required=True)
    parser.add_argument('--node-sha256', required=True)
    parser.add_argument('--base-port', type=int, default=45100)
    parser.add_argument('--inspect-source', action='store_true',
                        help='read two native source templates without publication, signing or submission')
    args = parser.parse_args()
    os.umask(0o077)
    r, checkpoint, out = args.session, args.checkpoint, args.output
    require(sys.platform == 'darwin' and all(p.resolve(strict=True) == p for p in (r, checkpoint, out))
            and not out.is_relative_to(r) and not r.is_relative_to(out), 'expected isolated Mac source and output')
    plan = audit(out/'verification.json', ready=True)
    require(plan['session'] == out.name and len(plan['groups']['NOT_RUN']) == 46, 'not a new recovery plan')
    verified = source(r, checkpoint, args.digest, args.node_sha256)
    store(out/'fees.json', fees(r, checkpoint, args.digest))

    def interrupt(*_):
        raise InterruptedError('recovery stopped')

    signal.signal(signal.SIGTERM, interrupt)
    for index, mode in enumerate(('restart', 'sync')):
        run(r, out, mode, args.base_port+index*100, verified, inspect_source=args.inspect_source)
    result = compare(r, checkpoint, args.digest, out/'restart', out/'sync')
    store(out/'comparison.json', result)
    store(out/'recovered.json', references(out, verified))
    if args.inspect_source:
        from testnet12_tb1_source_probe import compare_templates
        store(out/'templates.json', compare_templates(r, checkpoint, args.digest, out))
    print('verified', result['blue'], result['daa'], flush=True)


if __name__ == '__main__':
    main()
