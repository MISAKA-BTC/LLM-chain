"""Check funded EXEC and PANEL Ready carriers on four real loopback TB1 nodes."""
import argparse
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time

from palw_devnet_reorg import agreed, connect, heartbeat
from protected_claim_observation import block_read, require
from protected_historical_clock import ProtectedHistoricalClock
from protected_inventory_acceptance import observe_transaction
from protected_private_registration_run import retry_retained_sink, wait_until


def run(binary, generator, work, metal, profile):
    work.mkdir(mode=0o700)
    config = work / 'config'
    meta = json.loads(subprocess.check_output([generator, config, profile], timeout=45))
    expected = dict(genesisHash=meta['genesis'], consensusParamsId=meta['consensusParamsId'])
    node_args = ['--private-probe-salt=' + '1f' * 32, '--private-probe-tb1-dir=' + str(config),
                 '--testnet', '--netsuffix=12', '--nodnsseed', '--outpeers=0', '--disable-upnp', '--unsaferpc',
                 '--nologfiles', '--ram-scale=0.15', '--palw-host-memory-budget=10737418240', '--palw-host-node-count=4']
    dirs = [config / f'holder-{i}' for i in range(4)]
    with ExitStack() as stack:
        clock = stack.enter_context(ProtectedHistoricalClock(work / 'clock', meta['genesis'], meta['genesisMs'],
                                                            meta['genesisMs'], profile=profile))
        nonce_dir = work / "nonce" if metal else None
        if nonce_dir:
            nonce_dir.mkdir(mode=0o700)
        sockets = [stack.enter_context(closing(socket.socket())) for _ in range(16)]
        for sock in sockets:
            sock.bind(('127.0.0.1', 0))
        ports = [s.getsockname()[1] for s in sockets]
        addresses = [f'127.0.0.1:{port}' for port in ports[:4]]
        clients = []
        for i, directory in enumerate(dirs):
            (directory / 'vss-peers.json').write_text(json.dumps(addresses))
            for sock in sockets[i::4]:
                sock.close()
            args = [*node_args, '--appdir=' + str(work / f'db-{i}'), '--palw-tb1-holder-dir=' + str(directory),
                    f'--listen=127.0.0.1:{ports[i+4]}', f'--rpclisten=127.0.0.1:{ports[i+8]}',
                    f'--rpclisten-json=127.0.0.1:{ports[i+12]}']
            permit = clock.directory / 'heartbeat-permit.json' if i == 0 else None
            if permit:
                args.append('--palw-heartbeat-miner-address=' + meta['pay'])
            clock.start_peer(f'peer-{i}', binary, args, heartbeat_permit=permit, heartbeat_nonce_dir=nonce_dir if permit else None)
        clock.seal(timeout=60)
        startup_deadline = time.monotonic() + 150
        for port in ports[12:]:
            def ready():
                clock._alive()
                return connect(port)
            clients.append(stack.enter_context(closing(wait_until(startup_deadline, ready))))
        for client in clients[1:]:
            client.call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=ports[4]), isPermanent=True))
        wait_until(time.monotonic()+30, lambda: all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients) or None)
        wait_until(time.monotonic()+45, lambda: all(f'slot {i} completed 60 authenticated VSS transfers'
                   in (clock.directory / f'peer-{i}.log').read_text() for i in range(4)) or None)
        manifests = [json.loads((work / f'db-{i}/rfc12-private-probe-v1.json').read_bytes()) for i in range(4)]
        require(all(m == manifests[0] and m['genesis'] == meta['genesis'] and m['skipProofOfWork'] is False
                    and m['consensusParamsId'] == meta['consensusParamsId'] for m in manifests), 'private policy mismatch')
        require((manifests[0]['retirement'] is not None) == (profile == 'tb1-native-v1'), 'unexpected settlement policy')
        before = agreed(clients, expected)
        require(before and before['sink'] == meta['genesis'], 'exchange must finish at genesis')
        if metal:
            worker = Path(__file__).with_name('tfo3-heartbeat-metal') / 'worker.py'
            gpu_log = stack.enter_context((work / 'nonce-worker.log').open('w'))
            gpu = stack.enter_context(subprocess.Popen([sys.executable, worker, '--dir', nonce_dir, '--seconds', '150',
                                     '--hash-limit', str(1 << 32)], stdout=gpu_log, stderr=gpu_log))
            stack.callback(gpu.terminate)
        # H2 may withhold a second heartbeat in the same DAA relay slot.
        # Reoffer only a retained direct child through the ordinary RPC validator.
        retried = set()
        def synchronize():
            views = [c.call('getBlockDagInfo') for c in clients]
            retried.update(v['sink'] for v in views if any(v['sink'] != peer['sink'] for peer in views)
                           and v['sink'] != before['sink'])
            retry_retained_sink(clients, views, relay_missing=True)
        def step(view):
            return heartbeat(clock, clients, expected, view, on_disagreement=synchronize)
        selected = []
        for _ in range(6):
            before = step(before)
            header = block_read(clients[0], before['sink'])['header']
            require(header['blueScore'] == len(selected)+1 and header['powAlgoId'] == 8, 'unexpected selected heartbeat')
            selected.append(before['sink'])
        def packets():
            result = {}
            for i, directory in enumerate(dirs):
                files = list((directory / 'outbox').glob('*.tb1ready'))
                if len(files) != 8:
                    return None
                for path in files:
                    packet = path.read_bytes()
                    result[packet.hex()] = (i, path.name)
            require(len(result) == 32, 'duplicate or missing Ready')
            return result
        published = wait_until(time.monotonic()+30, packets)

        def funded():
            rows = {}
            # A quiet relay queue may flush on the next block. First check
            # that each holder's ordinary local mempool admitted its own row.
            for i, client in enumerate(clients):
                entries = client.call('getMempoolEntries', dict(includeOrphanPool=False, filterTransactionPool=False))['mempoolEntries']
                local = [e for e in entries if published.get(e['transaction']['payload'], (None,))[0] == i]
                if not local:
                    return None
                require(len(local) == 1, 'duplicate funded Ready for holder')
                entry = local[0]
                tx = entry['transaction']
                _, name = published[tx['payload']]
                require(name == f"{meta['rounds'][i % 2]}-{i}-{i}.tb1ready", 'wrong round, dealer or holder')
                prev = tx['inputs'][0]['previousOutpoint']
                points = json.loads((dirs[i] / 'ready-fees.json').read_text())['outpoints']
                require(points[i % 2][i] == f"{prev['transactionId']}:{prev['index']}", 'foreign fee input')
                require(len(tx['inputs']) == len(tx['outputs']) == 1 and 0 < entry['fee'] <= 1_000_000, 'unexpected fee or change')
                rows[tx['verboseData']['transactionId']] = dict(slot=i, outbox=name, fee=entry['fee'],
                    payloadSha256=hashlib.sha256(bytes.fromhex(tx['payload'])).hexdigest())
            return rows if len(rows) == 4 and len({r['slot'] for r in rows.values()}) == 4 else None

        try:
            rows = wait_until(time.monotonic()+30, funded)
        except TimeoutError:
            for i, client in enumerate(clients):
                entries = client.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
                print('peer', i, 'pool', [(e['transaction']['verboseData']['transactionId'],
                      published.get(e['transaction']['payload']), e['fee']) for e in entries], file=sys.stderr)
            raise
        view = before
        for blue in range(7, 13):
            view = step(view)
            block = block_read(clients[0], view['sink'], transactions=True)
            require(block['header']['blueScore'] == blue, 'unexpected carrying height')
            for tx in block['transactions']:
                row = rows.get(tx['verboseData']['transactionId'])
                if row is None:
                    continue
                original = dirs[row['slot']] / 'outbox' / row['outbox']
                require(bytes.fromhex(tx['payload']) == original.read_bytes(), 'block payload differs from signed Ready')
                require('carryingBlock' not in row, 'duplicate Ready on selected chain')
                row['carryingBlock'] = view['sink']
                row['blueScore'] = blue
            if all('carryingBlock' in row for row in rows.values()):
                break
        require(all('carryingBlock' in row for row in rows.values()), 'Ready missing before qualification cutoff')
        final = step(view)
        for txid, row in rows.items():
            evidence = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=before['sink'], transactionId=txid),
                                            maximum_chain_blocks=8) for c in clients]
            require(len({e['acceptingBlock'] for e in evidence}) == 1, 'peers disagree on Ready acceptance')
            row['acceptingBlock'] = evidence[0]['acceptingBlock']
        for peer in clock.peers.values():
            peer['child'].send_signal(signal.SIGINT)
        exits = [peer['child'].wait(timeout=20) for peer in clock.peers.values()]
        require(exits == [0] * 4, 'node shutdown failed')
        return dict(**expected, profile=profile, nodeExitCodes=exits, observedDivergentTips=sorted(retried), selectedThroughConsistent=selected, terminalSink=final['sink'],
                    holderCount=4, readyPackets=len(published), transactions=rows, skipProofOfWork=manifests[0]['skipProofOfWork'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('node', 'generator', 'work'):
        parser.add_argument('--'+option, type=Path, required=True)
    parser.add_argument('--metal', action='store_true', help='use the local bounded Metal nonce search')
    parser.add_argument('--profile', choices=['tb1-v1', 'tb1-native-v1'], default='tb1-native-v1')
    args = parser.parse_args()
    result = run(args.node.resolve(strict=True), args.generator.resolve(strict=True), args.work.resolve(), args.metal, args.profile)
    (args.work / 'result.json').write_text(json.dumps(result, indent=2)+'\n')
    print(json.dumps(result))
