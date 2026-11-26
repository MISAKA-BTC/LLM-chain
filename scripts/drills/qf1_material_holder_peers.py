"""Open two material-only resident services on copies of a sealed private TB1 prefix."""
import argparse
from contextlib import ExitStack, closing
import fcntl
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time

from palw_devnet_reorg import agreed, connect
from rfc12_acceptance_observe import rfc12_state_value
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


def run(binary, source, scratch, generator):
    saved = json.loads((source / 'result.json').read_bytes())
    if saved['nodeExitCodes'] != [0] * 4 or saved['skipProofOfWork'] is not False:
        raise ValueError('expected a closed short-profile registration prefix')
    expected = {k: saved[k] for k in ('genesisHash', 'consensusParamsId')}
    with tempfile.TemporaryDirectory(dir=scratch) as workspace, ExitStack() as ports:
        root = Path(workspace)
        addresses = []
        funding = {}
        panel_actor = None
        fee_cap = 2_000_000
        for i in range(2):
            allocated = []
            for _ in range(3):
                sock = ports.enter_context(closing(socket.socket()))
                sock.bind(('127.0.0.1', 0))
                allocated.append(sock)
            addresses.append(allocated)
            restore_peer(source / f'db-{i}', root / f'db-{i}', indexed=False)
            directory = root / f'holder-{i}'
            role = "request" if i == 0 else "answer"
            identity = json.loads(subprocess.check_output(
                [generator, '--material-holder', source / 'config', role, directory], timeout=30))
            if any(identity[k] != v for k, v in expected.items()):
                raise ValueError('holder enrollment differs from the saved genesis or rules')
            if panel_actor is not None and panel_actor != identity['actor']:
                raise ValueError('source and requester disagree on the candidate')
            panel_actor = identity['actor']
            # Each accepted Ready returned its sole output to this slot's fixture payer.
            ready = sorted(txid for txid, row in saved['transactions'].items()
                           if row['slot'] == i and row.get('acceptingBlock'))
            if len(ready) < 2:
                raise ValueError('two accepted Ready transactions per payer are required')
            points = [txid + ':0' for txid in ready[:2]]
            funding.update(dict.fromkeys(points, identity['scriptPublicKey']))
            spec = dict(material_only_genesis=expected['genesisHash'], maximum_fee_sompi=fee_cap,
                        outpoints=[[None] * 4 for _ in range(2)])
            if i == 0:
                spec['panel_material'] = dict(outpoints=points, end_record=True)
            else:
                # The selected Ready is a real transaction, with no QF1 Original or outstanding case.
                spec['panel_answers'] = [dict(original=ready[0], actor=panel_actor, outpoints=points)]
            (directory / 'ready-fees.json').write_text(json.dumps(spec))
        endpoints = [[s.getsockname()[1] for s in row] for row in addresses]
        baseline = None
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
                ids = [c.call('getInfo')['p2pId'] for c in clients]
                if ids[0] == ids[1]:
                    raise ValueError('duplicate resident peer identity')
                def connected(i):
                    return any(peer['id'] == ids[1 - i] for peer in clients[i].call('getConnectedPeerInfo')['peerInfo'])
                if not connected(1):
                    clients[1].call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=endpoints[0][0]), isPermanent=True))
                wait(lambda: connected(0) and connected(1), running)
                view = wait(lambda: agreed(clients, expected), running)
                if view['sink'] != saved['terminalSink']:
                    raise ValueError('selected tip differs from saved fixture')
                snapshots = [rfc12_state_value(client, list(funding)) for client in clients]
                if snapshots[0] != snapshots[1] or snapshots[0]['virtualSelectedParent'] != view['sink']:
                    raise ValueError('peers disagree on selected funding')
                coins = snapshots[0]['pointStates']
                for point, script in funding.items():
                    coin = coins[point]
                    if not coin or coin['isCoinbase'] or coin['amount'] <= fee_cap or coin['scriptPublicKey'] != script:
                        raise ValueError('missing or incorrectly funded holder input ' + point)
                if baseline is not None and baseline != coins:
                    raise ValueError('holder funding changed across restart')
                for client in clients:
                    pool = client.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))
                    for entry in pool['mempoolEntries']:
                        for tx_input in entry['transaction']['inputs']:
                            prev = tx_input['previousOutpoint']
                            if f"{prev['transactionId']}:{prev['index']}" in funding:
                                raise ValueError('holder funding spent in mempool without a selected case')
                baseline = coins
                print(json.dumps(dict(cycle=cycle, pids=[p.pid for p, _ in running], sink=view['sink'],
                                      daa=view['virtualDaaScore'], fundedInputs=len(coins),
                                      amountsSompi=[coins[p]['amount'] for p in funding])))
            if any(p.returncode != 0 for p, _ in running):
                raise RuntimeError('unclean daemon shutdown')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('binary', type=Path)
    parser.add_argument('source', type=Path)
    parser.add_argument('--scratch', type=Path)
    parser.add_argument('--fixture-generator', type=Path)
    args = parser.parse_args()
    run(args.binary.resolve(), args.source.resolve(), args.scratch,
        args.fixture_generator or args.binary.resolve().parent / "examples/tb1-ready-fixture")
