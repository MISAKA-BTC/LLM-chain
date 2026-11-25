"""Resume a closed four-peer TB1 claim fixture and observe ordinary anchor production."""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import time

from copy_closed_rocksdb import copy_closed_db
from palw_devnet_reorg import agreed, connect
from protected_claim_observation import block_read, require
from protected_historical_clock import ProtectedHistoricalClock
from protected_private_registration_run import wait_until
from tb1_exec_window import anchor_history


def restore_peer(source, target):
    net = Path('misaka-testnet-12')
    data = net / 'datadir'
    (target / data / 'consensus').mkdir(parents=True)
    databases = [data / 'meta', data / 'utxoindex']
    databases.extend(data / 'consensus' / db.name for db in (source / data / 'consensus').iterdir())
    for db in databases:
        copy_closed_db(source / db, target / db)
    for path in ('rfc12-private-probe-v1.json', net / 'palw-drill-genesis'):
        shutil.copyfile(source / path, target / path)
    if (source / net / 'palw-retention').exists():
        shutil.copytree(source / net / 'palw-retention', target / net / 'palw-retention')


def retained_peer_files(work, claim, capture):
    files = []
    for i in range(4):
        directory = work / f'db-{i}/misaka-testnet-12/palw-retention'
        for location in (Path('.'), Path('foreign')):
            for suffix in ('.material', '.answer'):
                relative = location / (claim + suffix)
                local = directory / relative
                if local.is_file():
                    files.append(dict(peer=i, file=str(relative), size=local.stat().st_size,
                                      exactProducerCapture=local.read_bytes() == capture if suffix == '.material' else None))
    return files


def run(node, generator, close, source, work, producer_peer=3):
    saved = json.loads((source / 'result.json').read_bytes())
    require(saved['nodeExitCodes'] == [0] * 4, 'source peers did not close cleanly')
    accepted = saved['acceptedAttempt']
    row = accepted['claim']
    config = close / 'config'
    meta = json.loads(subprocess.check_output([generator, '--describe', config, 'tb1-short-v1'], timeout=45))
    expected = dict(genesisHash=meta['genesis'], consensusParamsId=meta['consensusParamsId'])
    require(all(saved[k] == v for k, v in expected.items()), 'source rules mismatch')
    require(shutil.disk_usage(work.parent).free > 512 << 20 and shutil.disk_usage(Path.home()).free >= 12 << 30,
            'fixture storage floor before copying')
    work.mkdir(mode=0o700)
    close_row = json.loads((close / 'result.json').read_bytes())['execClose']
    current = json.loads((source / 'clock/clock.json').read_bytes())['timestampMs']
    with ExitStack() as stack:
        clock = stack.enter_context(ProtectedHistoricalClock(work / 'clock', meta['genesis'], meta['genesisMs'],
                                                            current, profile='tb1-short-v1'))
        sockets = [stack.enter_context(closing(socket.socket())) for _ in range(12)]
        for sock in sockets:
            sock.bind(('127.0.0.1', 0))
        ports = [s.getsockname()[1] for s in sockets]
        for i, index in enumerate((5, 6, 7, 4)):
            db = work / f'db-{i}'
            restore_peer(source / f'db-{i}', db)
            seed = work / f'seat-{index}.seed'
            seat = json.loads(subprocess.check_output([
                generator, '--prepare-producer', config, 'tb1-short-v1', close / 'close.borsh',
                close_row['receipt']['block'], close_row['state']['root'], str(index), seed,
            ], timeout=45))
            require(seat['bond'] == (saved['bond'] if i == 3 else saved['independentPanels'][i]['bond']), 'seat mismatch')
            for s in sockets[i::4]:
                s.close()
            args = ['--private-probe-salt=' + '1f' * 32, '--private-probe-tb1-dir=' + str(config), '--appdir=' + str(db),
                    '--testnet', '--netsuffix=12', '--nodnsseed', '--outpeers=0', '--disable-upnp', '--unsaferpc',
                    '--nologfiles', '--ram-scale=0.15', '--palw-host-memory-budget=10737418240', '--palw-host-node-count=4',
                    '--utxoindex', '--enable-unsynced-mining',
                    '--palw-producer-key=' + str(seed), '--palw-producer-bond=' + seat['bond'],
                    '--palw-fee-outpoint=' + seat['fee'], '--palw-producer-pay-address=' + seat['address']]
            if i != 3:
                args.append('--palw-panel')
            if i == producer_peer:
                args.append('--palw-produce')
            args.extend(f'--{key}=127.0.0.1:{port}' for key, port in zip(('listen','rpclisten','rpclisten-json'), ports[i::4]))
            clock.start_peer(f'peer-{i}', node, args)
        clock.seal(timeout=60)
        clients = [stack.enter_context(closing(wait_until(time.monotonic()+60, lambda: connect(port)))) for port in ports[8:]]
        for c in clients[1:]:
            c.call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=ports[0]), isPermanent=True))
        wait_until(time.monotonic()+30, lambda: all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients) or None)
        capture = work / 'db-3/misaka-testnet-12/palw-retention' / (row['claimId'] + '.material')
        block_file = work / 'accepted-block.json'
        block_file.write_text(json.dumps(block_read(clients[0], row['acceptedBlock'], transactions=True)))
        until = time.monotonic() + 150
        observed = []
        while time.monotonic() < until:
            clock._alive()
            require(shutil.disk_usage(work).free > 512 << 20 and shutil.disk_usage(Path.home()).free >= 12 << 30,
                    'fixture storage floor')
            view = agreed(clients, expected)
            if view and (not observed or view['sink'] != observed[-1]['tip']):
                details = [json.loads(c.call('getPalwClaimDetail', dict(claimHex=row['claimId']))['viewJson']) for c in clients]
                if all(d['tipBlock'] == view['sink'] for d in details):
                    claim = details[0]['claim']
                    require(all(d['claim'] == claim for d in details) and claim['acceptedBlock'] == row['acceptedBlock'],
                            'claim disagreement on common tip')
                    h = block_read(clients[0], view['sink'])['header']
                    observed.append(dict(tip=view['sink'], daa=h['daaScore'], algo=h['powAlgoId'], claim=claim))
                    if claim['phase'] in ('voided', 'final'):
                        break
            time.sleep(.4)
        require(observed, 'no common claim observation after restart')
        history = anchor_history(clients[0], observed[-1]['tip'], row)
        statuses = [client.call('getPalwNodeStatus') for client in clients]
        panel_states = [client.call('getPalwPanelAssignments', dict(claimId=row['claimId'], seatId=''))
                        for client in clients]
        status = statuses[producer_peer]
        for peer in clock.peers.values():
            peer['child'].send_signal(signal.SIGINT)
        exits = [p['child'].wait(timeout=20) for p in clock.peers.values()]
        require(exits == [0] * 4, 'peer shutdown failed')
    replay_args = [generator, '--replay-attempt', config, block_file, row['acceptedBlock'], row['claimId'], capture]
    answer = capture.with_suffix('.answer')
    if answer.is_file():
        replay_args.append(answer)
    replay = json.loads(subprocess.check_output(replay_args, timeout=30))
    require(replay['matchedBytes'] == accepted['retainedBytes'] and replay['outputRoot'] == accepted['outputRoot'],
            'replay differs from original four-peer acceptance')
    files = retained_peer_files(work, row['claimId'], capture.read_bytes())
    return dict(**expected, producerPeer=producer_peer, retainedFiles=files,
                peers=[{k: s[k] for k in ('producerBond','draws','producedBlocks','networkLost','panelRunning')} for s in statuses],
                panelAssignments=panel_states, claimId=row['claimId'], observations=observed, history=history, replay=replay,
                producer={k: status[k] for k in ('draws','producedBlocks','producerReason')}, nodeExitCodes=exits)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ('node','generator','close','source','work'):
        parser.add_argument('--' + flag, required=True, type=Path)
    parser.add_argument('--producer-peer', type=int, choices=range(4), default=3,
                        help='run one producer on the chosen funded node, keeping panels on peers 0 through 2')
    args = parser.parse_args()
    result = run(**vars(args))
    (args.work / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
