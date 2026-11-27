"""Reopen a saved TB1 four-peer fixture, one offline peer at a time, and check its UTXO index."""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time

from palw_devnet_reorg import connect
from palw_devnet_volume import S3_FREE_FLOOR, volume_writer
from protected_claim_observation import block_read, require
from protected_registration_workflow import chain_identity
from tb1_resume_claim import restore_peer, scratch_reserve


def check_peer(node, config, saved, db, log):
    with ExitStack() as sockets:
        ports = []
        for _ in range(3):
            listener = sockets.enter_context(closing(socket.socket()))
            listener.bind(('127.0.0.1', 0))
            ports.append(listener.getsockname()[1])
    args = [node, '--private-probe-profile=tb1-short-v1', '--private-probe-salt=' + '1f' * 32,
            '--private-probe-tb1-dir=' + str(config), '--appdir=' + str(db), '--testnet', '--netsuffix=12',
            '--nodnsseed', '--outpeers=0', '--disable-upnp', '--nologfiles', '--utxoindex', '--ram-scale=0.15']
    args.extend(f'--{option}=127.0.0.1:{port}' for option, port in zip(('listen', 'rpclisten', 'rpclisten-json'), ports))
    with log.open('wb') as output:
        child = subprocess.Popen(args, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 120
            while True:
                require(child.poll() is None, 'peer exited during startup')
                require(shutil.disk_usage(db).free >= scratch_reserve(db)
                        and shutil.disk_usage(Path.home()).free >= S3_FREE_FLOOR, 'storage below reserve')
                require(time.monotonic() < deadline, 'peer RPC startup timed out')
                rpc = connect(ports[-1])
                if rpc:
                    break
                time.sleep(.25)
            with closing(rpc):
                dag, _ = chain_identity(rpc, saved)
                observed = saved['observations'][-1]
                require(dag['sink'] == observed['sink'], 'unexpected restored tip')
                block = block_read(rpc, dag['sink'], transactions=True)
                require(block['header']['daaScore'] == observed['daa'], 'unexpected restored DAA')
                claim = saved['acceptedAttempt']['claim']
                detail = json.loads(rpc.call('getPalwClaimDetail', dict(claimHex=claim['claimId']))['viewJson'])
                require(detail['tipBlock'] == dag['sink'] and detail['claim']['acceptedBlock'] == claim['acceptedBlock'],
                        'restored claim differs')
                require(rpc.call('getInfo')['isUtxoIndexed'], 'UTXO index disabled')
                supply = rpc.call('getCoinSupply')['circulatingSompi']
                require(int(supply) > 0, 'empty indexed supply')
        finally:
            if child.poll() is None:
                child.send_signal(signal.SIGINT)
                try:
                    child.wait(timeout=25)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
        require(child.returncode == 0, 'peer shutdown failed')
        return dict(tip=dag['sink'], daa=observed['daa'], circulatingSompi=supply, exitCode=child.returncode)


def run(node, source, config, scratch):
    saved = json.loads((source / 'result.json').read_bytes())
    require(saved['nodeExitCodes'] == [0] * 4, 'source was not closed cleanly')
    require(shutil.disk_usage(Path.home()).free >= S3_FREE_FLOOR, 'host below reserve')
    rows = []
    with volume_writer(scratch, scratch_reserve(scratch)):
        for i in range(4):
            with tempfile.TemporaryDirectory(dir=scratch) as tmp:
                db = Path(tmp) / 'peer'
                restore_peer(source / f'db-{i}', db)
                indexed = (db / 'misaka-testnet-12/datadir/utxoindex/CURRENT').is_file()
                log = Path(tmp) / 'node.log'
                try:
                    result = check_peer(node, config, saved, db, log)
                except Exception:
                    if log.exists():
                        print(log.read_text(errors='replace')[-3500:], flush=True)
                    raise
                require(not rows or rows[0]['circulatingSompi'] == result['circulatingSompi'], 'peer supply disagreement')
                rows.append(result)
                print(json.dumps(dict(peer=i, indexRestored=indexed, **result)), flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('node', 'source', 'config', 'scratch'):
        parser.add_argument('--' + name, type=Path, required=True)
    run(**{k: v.resolve(strict=True) for k, v in vars(parser.parse_args()).items()})
