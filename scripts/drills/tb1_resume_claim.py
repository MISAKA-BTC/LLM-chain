"""Resume a closed four-peer TB1 claim fixture and observe ordinary anchor production."""
import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import time
from tempfile import NamedTemporaryFile

from copy_closed_rocksdb import copy_closed_db
from palw_devnet_reorg import agreed, connect
from palw_devnet_spent import pinned_carriage
from palw_devnet_snapshot import copy_regular_file, copy_stopped_tree
from palw_devnet_volume import S3_FREE_FLOOR, volume_writer
from protected_claim_observation import block_read, require
from protected_historical_clock import ProtectedHistoricalClock
from protected_private_registration_run import wait_until
from tb1_exec_window import anchor_history


def save_evidence(path, value):
    with NamedTemporaryFile(mode='w', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(value, stream, indent=2)
            stream.write('\n')
            stream.flush()
            os.fsync(stream.fileno())
            os.replace(temporary, path)
            directory = os.open(path.parent, os.O_RDONLY)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
        finally:
            temporary.unlink(missing_ok=True)


def capture_capacity(directory):
    # This drill starts the producer without a global storage budget. Match
    # retention_reserve_bytes_v1 and the non-empty capture admission check.
    total, _, free = shutil.disk_usage(directory)
    reserve = max(8 << 30, total // 1000 * 50)
    return dict(totalBytes=total, availableBytes=free, reserveBytes=reserve,
                missingForFirstByte=max(0, reserve + 1 - free))


def scratch_reserve(directory):
    # A scratch directory on the host volume shares the host's operating floor.
    return S3_FREE_FLOOR if directory.stat().st_dev == Path.home().stat().st_dev else 512 << 20


def restore_peer(source, target, *, indexed=None):
    reserve = scratch_reserve(target.parent)
    net = Path('misaka-testnet-12')
    data = net / 'datadir'
    retained = source / net / 'palw-retention'
    if retained.is_symlink() or any(path.is_symlink() for path in retained.rglob('*')):
        raise ValueError('retained claim materials must be local to the sealed peer')
    target.mkdir(mode=0o700)
    try:
        (target / data / 'consensus').mkdir(parents=True)
        databases = [data / 'meta']
        # Some saved peers omit the rebuildable UTXO index. The node still
        # starts with --utxoindex; any index present must pass the DB checks.
        if indexed or (indexed is None and os.path.lexists(source / data / 'utxoindex')):
            databases.append(data / 'utxoindex')
        databases.extend(data / 'consensus' / db.name for db in (source / data / 'consensus').iterdir())
        for db in databases:
            copy_closed_db(source / db, target / db, reserve=reserve)
        for path in ('rfc12-private-probe-v1.json', net / 'palw-drill-genesis'):
            copy_regular_file(source / path, target / path, reserve)
        if retained.exists():
            copy_stopped_tree(retained, target / net / 'palw-retention', min_free_bytes=reserve)
    except BaseException:
        shutil.rmtree(target)
        raise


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


def holder_routes(config):
    """Use the existing leased custody and enrolled VSS endpoints on this isolated genesis."""
    holders = [config / f'holder-{i}' for i in range(4)]
    routes = [json.loads((directory / 'vss-peers.json').read_bytes()) for directory in holders]
    addresses = routes[0]
    require(all(row == addresses for row in routes) and len(addresses) == len(set(addresses)) == 4,
            'inconsistent enrolled VSS routes')
    ports = []
    for address in addresses:
        host, _, port = address.partition(':')
        require(host == '127.0.0.1' and port.isdecimal() and 0 < int(port) < 65536,
                'expected loopback holder address')
        ports.append(int(port))
    require(len(set(ports)) == 4, 'duplicate holder listener')
    return holders, ports


def release_files(holders):
    return [set(path.name for path in (directory / 'outbox').glob('*.tb1rel')) for directory in holders]


def holder_cut(generator, close, source, saved, meta):
    record = json.loads((close / 'result.json').read_bytes())
    require(record['genesisHash'] == saved['genesisHash'] == meta['genesis']
            and record['consensusParamsId'] == saved['consensusParamsId'] == meta['consensusParamsId']
            and saved['source'] == record['terminalSink'] and record['skipProofOfWork'] is False,
            'holder custody and claim must descend from the same saved EXEC fixture')
    row = record['execClose']
    cut = json.loads(subprocess.check_output([
        generator, '--read-verifier-cut', close / 'config', 'tb1-short-v1', close / 'close.borsh',
        row['receipt']['block'], row['state']['root'],
    ], timeout=45))
    require(cut == row['verifierCut'] and cut['committedRoot'] == row['receipt']['committedRoot']
            and cut['execDeadlineExclusive'] == meta['windows'][0][2], 'saved verifier cut mismatch')
    clock = json.loads((source / 'clock/clock.json').read_bytes())
    require(clock['genesis'] == meta['genesis'], 'claim clock differs from enrolled genesis')
    return cut


def replay_retained_attempt(generator, config, block_file, accepted, capture):
    row = accepted['claim']
    replay_args = [generator, '--replay-attempt', config, block_file, row['acceptedBlock'], row['claimId'], capture]
    answer = capture.with_suffix('.answer')
    if answer.is_file():
        replay_args.append(answer)
    replay = json.loads(subprocess.check_output(replay_args, timeout=30))
    require(replay['matchedBytes'] == accepted['retainedBytes'] and replay['outputRoot'] == accepted['outputRoot'],
            'replay differs from original four-peer acceptance')
    if answer.is_file():
        require(replay.get('matchedAnswerBytes') == answer.stat().st_size, 'retained answer was not verified')
    return replay


def accepted_certificates(clients, generator, config, work, sink, close, *, profile='tb1-short-v1'):
    # Pin one child header and independently compare its parent carriage on
    # all peers. The Rust reader reopens that carriage and derives its root.
    with NamedTemporaryFile(dir=work) as stream:
        state = pinned_carriage(clients[0], sink, stream)
        stream.flush()
        require(all(pinned_carriage(peer, sink) == state for peer in clients[1:]), 'certificate state disagreement')
        result = json.loads(subprocess.check_output([
            generator, '--read-certificate-pair', config, profile, stream.name,
            state['parent'], state['root'], close,
        ], timeout=45))
    blocks = [block_read(peer, sink) for peer in clients]
    require(all(block['verboseData']['isChainBlock'] and block['header'] == blocks[0]['header'] for block in blocks),
            'observed certificate state left the selected branch')
    header = blocks[0]['header']
    require(result['point'] == state['parent'] and result['execClose'] == close
            and result['committedRoot'] == header['palwStateRoot'], 'certificate receipt opening differs from header')
    return dict(sink=sink, carriage=state, **result)


def run(node, generator, close, source, work, producer_peer=3, with_holders=False, replay_generator=None, require_certificates=False):
    require(not require_certificates or with_holders, 'certificate verification requires live enrolled holders')
    with volume_writer(work.parent, scratch_reserve(work.parent)):
        return _run(node, generator, close, source, work, producer_peer, with_holders, replay_generator, require_certificates)


def _run(node, generator, close, source, work, producer_peer, with_holders, replay_generator, require_certificates):
    saved = json.loads((source / 'result.json').read_bytes())
    require(saved['nodeExitCodes'] == [0] * 4, 'source peers did not close cleanly')
    accepted = saved['acceptedAttempt']
    row = accepted['claim']
    config = close / 'config'
    meta = json.loads(subprocess.check_output([generator, '--describe', config, 'tb1-short-v1'], timeout=45))
    expected = dict(genesisHash=meta['genesis'], consensusParamsId=meta['consensusParamsId'])
    require(all(saved[k] == v for k, v in expected.items()), 'source rules mismatch')
    capacity = capture_capacity(work.parent)
    print('TB1 capture capacity before restore', json.dumps(capacity), flush=True)
    require(shutil.disk_usage(work.parent).free > 512 << 20 and shutil.disk_usage(Path.home()).free >= 12 << 30,
            'fixture storage floor before copying')
    holders, holder_ports = holder_routes(config) if with_holders else ([], [])
    cut = holder_cut(generator, close, source, saved, meta) if with_holders else None
    for directory in holders:
        journals = [p for p in (directory / 'custody').glob('*.tb1-exposure') if p.is_file() and not p.is_symlink()]
        require(len(journals) == 2, 'existing EXEC and PANEL exposure journals required for holder restart')
    prior_releases = release_files(holders)
    work.mkdir(mode=0o700)
    close_row = json.loads((close / 'result.json').read_bytes())['execClose']
    current = json.loads((source / 'clock/clock.json').read_bytes())['timestampMs']
    with ExitStack() as copies:
        for i in range(4):
            db = work / f'db-{i}'
            restore_peer(source / f'db-{i}', db)
            copies.callback(shutil.rmtree, db)
        copies.pop_all()
    with ExitStack() as stack:
        clock = stack.enter_context(ProtectedHistoricalClock(work / 'clock', meta['genesis'], meta['genesisMs'],
                                                            current, profile='tb1-short-v1'))
        listeners = []
        for port in holder_ports:
            listener = stack.enter_context(closing(socket.socket()))
            listener.bind(('127.0.0.1', port))
            listeners.append(listener)
        sockets = [stack.enter_context(closing(socket.socket())) for _ in range(12)]
        for sock in sockets:
            sock.bind(('127.0.0.1', 0))
        ports = [s.getsockname()[1] for s in sockets]
        for i, index in enumerate((5, 6, 7, 4)):
            db = work / f'db-{i}'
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
            if with_holders:
                listeners[i].close()
                args.append('--palw-tb1-holder-dir=' + str(holders[i]))
            if i != 3:
                args.append('--palw-panel')
            if i == producer_peer:
                args.append('--palw-produce')
            args.extend(f'--{key}=127.0.0.1:{port}' for key, port in zip(('listen','rpclisten','rpclisten-json'), ports[i::4]))
            clock.start_peer(f'peer-{i}', node, args)
        clock.seal(timeout=60)
        # Each peer checks the enrolled model before opening RPC. Give the
        # four concurrent cold starts one shared deadline; surface an actual
        # peer exit immediately rather than waiting on a refused socket.
        def ready_client(port):
            clock._alive()
            return connect(port)

        startup_deadline = time.monotonic() + 150
        clients = [stack.enter_context(closing(wait_until(startup_deadline, lambda: ready_client(port)))) for port in ports[8:]]
        for c in clients[1:]:
            c.call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=ports[0]), isPermanent=True))
        wait_until(time.monotonic()+30, lambda: all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients) or None)
        if with_holders:
            for client in clients:
                block = client.call('getBlock', dict(hash=cut['point'], includeTransactions=False))['block']
                require(block['header']['hash'] == block['verboseData']['hash'] == cut['point']
                        and block['verboseData']['isChainBlock'] is True and block['header']['daaScore'] == cut['daa'],
                        'enrolled EXEC close is not selected on the resumed peer')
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
                    if with_holders:
                        readings = [c.call('getPalwSettlement', dict(daaScore=cut['daa'])) for c in clients]
                        snapshots = [reading['nativeSettlement'] for reading in readings]
                        readiness = [reading['nativeReadiness'] for reading in readings]
                        if any(row['generation'] != view['sink'] for row in snapshots + readiness):
                            observed.pop()
                            continue
                        require(all(snapshot == snapshots[0] for snapshot in snapshots)
                                and all(row == readiness[0] for row in readiness)
                                and snapshots[0]['rulesetId'] == meta['consensusParamsId']
                                and readiness[0]['finalized']['finalized'] == snapshots[0]['finalized']
                                and readiness[0]['stop'] == snapshots[0]['stop'], 'holder settlement disagreement')
                        observed[-1].update(pruningPoint=h['pruningPoint'], closeSettlement=snapshots[0], closeReadiness=readiness[0])
                    if not with_holders and claim['phase'] in ('voided', 'final'):
                        break
            time.sleep(.4)
        require(observed, 'no common claim observation after restart')
        certificate_evidence = (accepted_certificates(clients, generator, config, work, observed[-1]['tip'], cut['point'])
                                if require_certificates else None)
        history = anchor_history(clients[0], observed[-1]['tip'], row)
        statuses = [client.call('getPalwNodeStatus') for client in clients]
        panel_states = [client.call('getPalwPanelAssignments', dict(claimId=row['claimId'], seatId=''))
                        for client in clients]
        status = statuses[producer_peer]
        for peer in clock.peers.values():
            peer['child'].send_signal(signal.SIGINT)
        exits = [p['child'].wait(timeout=20) for p in clock.peers.values()]
        require(exits == [0] * 4, 'peer shutdown failed')
    holder_evidence = {}
    if with_holders:
        holder_evidence = dict(verifierCut=cut, previousHolderReleaseFiles=[sorted(names) for names in prior_releases],
                               newHolderReleaseFiles=[sorted(after - before)
                                                      for before, after in zip(prior_releases, release_files(holders))])
    observation = dict(**expected, **holder_evidence, captureCapacityBeforeRestore=capacity, source=saved['source'], acceptedAttempt=accepted, bond=saved['bond'],
                independentPanels=saved['independentPanels'], producerPeer=producer_peer,
                peers=[{k: s[k] for k in ('producerBond','draws','producedBlocks','networkLost','panelRunning')} for s in statuses],
                panelAssignments=panel_states, claimId=row['claimId'], observations=observed, history=history,
                producer={k: status[k] for k in ('draws','producedBlocks','producerReason')}, nodeExitCodes=exits)
    if require_certificates:
        observation['acceptedCertificates'] = certificate_evidence
    save_evidence(work / 'peer-observation.json', observation)
    if require_certificates:
        require(certificate_evidence['certificates'] is not None, 'missing linked EXEC and PANEL certificates on the observed branch')
    replay = replay_retained_attempt(replay_generator or generator, config, block_file, accepted, capture)
    files = retained_peer_files(work, row['claimId'], capture.read_bytes())
    return dict(**observation, replay=replay, retainedFiles=files)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ('node','generator','close','source','work'):
        parser.add_argument('--' + flag, required=True, type=Path)
    parser.add_argument('--replay-generator', type=Path, help='offline verifier for the retained capture and answer; defaults to --generator')
    parser.add_argument('--producer-peer', type=int, choices=range(4), default=3,
                        help='run one producer on the chosen funded node, keeping panels on peers 0 through 2')
    parser.add_argument('--with-holders', action='store_true',
                        help='resume all four enrolled holders with their existing custody and observe settlement at the EXEC close')
    parser.add_argument('--require-certificates', action='store_true',
                        help='require linked native EXEC and PANEL certificate receipts on the common four-peer state')
    args = parser.parse_args()
    result = run(**vars(args))
    save_evidence(args.work / 'result.json', result)
    (args.work / 'peer-observation.json').unlink()
