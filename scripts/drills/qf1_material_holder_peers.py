"""Open two material-only resident services on copies of a sealed private TB1 prefix."""
import argparse
from contextlib import ExitStack, closing
import fcntl
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time

from palw_devnet_reorg import agreed, connect
from tb1_resume_claim import restore_peer


def stop(process):
    if process.poll() is None:
        process.send_signal(signal.SIGTERM)
    try:
        process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()
        raise


def wait(read, processes, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        for proc, log in processes:
            if proc.poll() is not None:
                raise RuntimeError(log.read_text()[-2000:])
        value = read()
        if value:
            return value
        time.sleep(0.1)
    raise TimeoutError("local material holder timed out\n" + "\n".join(log.read_text()[-2500:] for _, log in processes))


def run(binary, source, scratch):
    saved = json.loads((source / 'result.json').read_bytes())
    if saved['nodeExitCodes'] != [0] * 4 or saved['skipProofOfWork'] is not False:
        raise ValueError('expected a closed short-profile registration prefix')
    expected = {k: saved[k] for k in ('genesisHash', 'consensusParamsId')}
    with tempfile.TemporaryDirectory(dir=scratch) as workspace, ExitStack() as ports:
        root = Path(workspace)
        addresses = []
        for i in range(2):
            allocated = []
            for _ in range(3):
                sock = ports.enter_context(closing(socket.socket()))
                sock.bind(('127.0.0.1', 0))
                allocated.append(sock)
            addresses.append(allocated)
            restore_peer(source / f'db-{i}', root / f'db-{i}', indexed=False)
            directory = root / f'holder-{i}'
            directory.mkdir(mode=0o700)
            spec = dict(material_only_genesis=expected['genesisHash'], maximum_fee_sompi=2_000_000,
                        outpoints=[[None] * 4 for _ in range(2)])
            # Startup fixture only. Neither role authorizes a spend from the saved prefix.
            points = [secrets.token_hex(64) + ':0' for _ in range(2)]
            if i == 0:
                spec['panel_material'] = dict(outpoints=points, end_record=True)
                (directory / 'panel-material.seed').write_bytes(secrets.token_bytes(32))
            else:
                spec['panel_answers'] = [dict(original=secrets.token_hex(64), actor=secrets.token_hex(64), outpoints=points)]
            (directory / 'ready-fee.seed').write_bytes(secrets.token_bytes(32))
            for seed in directory.glob('*.seed'):
                seed.chmod(0o600)
            (directory / 'ready-fees.json').write_text(json.dumps(spec))
        endpoints = [[s.getsockname()[1] for s in row] for row in addresses]
        for cycle in range(2):
            with ExitStack() as services:
                running = []
                clients = []
                for i, (p2p, grpc, rpc) in enumerate(endpoints):
                    for sock in addresses[i]:
                        sock.close()
                    log = root / f'node-{cycle}-{i}.log'
                    output = services.enter_context(log.open('wb'))
                    args = [binary, '--private-probe-profile=tb1-short-v1', '--private-probe-salt=' + '1f' * 32,
                            '--private-probe-tb1-dir=' + str(source / 'config'), '--testnet', '--netsuffix=12',
                            '--nodnsseed', '--outpeers=0', '--disable-upnp', '--unsaferpc', '--nologfiles',
                            '--ram-scale=0.15', '--palw-host-memory-budget=10737418240', '--palw-host-node-count=4',
                            '--appdir=' + str(root / f'db-{i}'), '--palw-tb1-holder-dir=' + str(root / f'holder-{i}'),
                            f'--listen=127.0.0.1:{p2p}', f'--rpclisten=127.0.0.1:{grpc}', f'--rpclisten-json=127.0.0.1:{rpc}']
                    proc = subprocess.Popen(args, stdout=output, stderr=subprocess.STDOUT)
                    services.callback(stop, proc)
                    running.append((proc, log))
                    clients.append(services.enter_context(closing(wait(lambda: connect(rpc), running, timeout=180))))
                    fd = os.open(root / f'holder-{i}', os.O_RDONLY)
                    try:
                        try:
                            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        except BlockingIOError:
                            pass
                        else:
                            raise RuntimeError('resident service does not own the material directory')
                    finally:
                        os.close(fd)
                if not clients[1].call('getConnectedPeerInfo')['peerInfo']:
                    clients[1].call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=endpoints[0][0]), isPermanent=True))
                wait(lambda: all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients), running)
                view = wait(lambda: agreed(clients, expected), running)
                if view['sink'] != saved['terminalSink']:
                    raise ValueError('selected tip differs from saved fixture')
                print(json.dumps(dict(cycle=cycle, pids=[p.pid for p, _ in running], sink=view['sink'], daa=view['virtualDaaScore'])))
            if any(p.returncode != 0 for p, _ in running):
                raise RuntimeError('unclean daemon shutdown')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('binary', type=Path)
    parser.add_argument('source', type=Path)
    parser.add_argument('--scratch', type=Path)
    args = parser.parse_args()
    run(args.binary.resolve(), args.source.resolve(), args.scratch)
