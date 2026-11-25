"""Exercise the original EXEC release interval on four peers from a sealed private fixture."""
import hashlib
import json
from pathlib import Path
import shutil
import signal
import subprocess
import time

from copy_closed_rocksdb import copy_closed_db
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, require


def restore(source, work, meta, generator):
    saved = json.loads((source / 'result.json').read_bytes())
    close = saved['execClose']
    require(saved['profile'] == 'tb1-short-v1' and saved['skipProofOfWork'] is False
            and saved['genesisHash'] == meta['genesis'] and saved['consensusParamsId'] == meta['consensusParamsId']
            and saved['nodeExitCodes'] == close['coldReopen']['nodeExitCodes'] == [0] * 4
            and saved['terminalSink'] == close['coldReopen']['sink'] and close['coldReopen']['releasePackets'] == 0,
            'expected a closed, unexposed EXEC fixture on the same genesis and rules')
    cut = json.loads(subprocess.check_output([
        generator, '--read-verifier-cut', source / 'config', saved['profile'], source / 'close.borsh',
        close['receipt']['block'], close['state']['root'],
    ], timeout=45))
    require(cut['committedRoot'] == close['receipt']['committedRoot']
            and cut['execDeadlineExclusive'] == meta['windows'][0][2], 'verifier age cut differs from retained close')
    clock = json.loads((source / 'reopen-clock/clock.json').read_bytes())
    require(clock['genesis'] == meta['genesis'], 'saved clock genesis mismatch')
    for i in range(4):
        peer = Path(f'db-{i}/misaka-testnet-12')
        base = peer / 'datadir'
        (work / base / 'consensus').mkdir(parents=True)
        copy_closed_db(source / base / 'meta', work / base / 'meta')
        generations = list((source / base / 'consensus').iterdir())
        require(len(generations) == 1, 'expected one sealed consensus generation')
        copy_closed_db(generations[0], work / base / 'consensus' / generations[0].name)
        manifest = peer.parent / 'rfc12-private-probe-v1.json'
        probe = json.loads((source / manifest).read_bytes())
        require(probe['genesis'] == meta['genesis'] and probe['consensusParamsId'] == meta['consensusParamsId']
                and probe['skipProofOfWork'] is False, 'restored node identity mismatch')
        shutil.copyfile(source / manifest, work / manifest)
        shutil.copyfile(source / peer / 'palw-drill-genesis', work / peer / 'palw-drill-genesis')
    return saved, clock['timestampMs'], cut


def audit(clock, clients, dirs, meta, saved, before, step, cut):
    close = saved['execClose']
    first, end = meta['windows'][0][1:]
    require(all(pinned_carriage(c, before['sink']) == close['state'] for c in clients), 'restored close state mismatch')
    anchor = close['receipt']['block']
    anchor_daa = block_read(clients[0], anchor)['header']['daaScore']
    reserved = set(close['reservedPublicationInputs'])
    def check_inputs(txs):
        for tx in txs:
            for item in tx['inputs']:
                point = item['previousOutpoint']
                require(f"{point['transactionId']}:{point['index']}" not in reserved, 'immature publication fee spent')
    def journals():
        return {f'{i}/{p.name}': hashlib.sha256(p.read_bytes()).hexdigest()
                for i, directory in enumerate(dirs) for p in (directory / 'custody').glob('*.tb1-exposure')}
    original = journals()
    require(len(original) == 8, 'expected four pairs of exposure journals')
    def sample(view):
        header = block_read(clients[0], view['sink'])['header']
        results = [c.call('getPalwSettlement', dict(daaScore=anchor_daa)) for c in clients]
        snapshot = results[0]['nativeSettlement']
        readiness = results[0]['nativeReadiness']
        require(all(r['nativeSettlement'] == snapshot and r['nativeReadiness'] == readiness for r in results)
                and snapshot['generation'] == readiness['generation'] == view['sink']
                and snapshot['rulesetId'] == meta['consensusParamsId']
                and snapshot['stop'] == 'frontierNotCovered' and snapshot['finalized'] is None,
                'native certificate preconditions changed')
        for c in clients:
            pool = c.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
            check_inputs(e['transaction'] for e in pool)
        require(journals() == original and all(not list((d / 'outbox').glob('*.tb1rel')) for d in dirs),
                'unfinalized close exposed share material')
        return dict(sink=view['sink'], daa=header['daaScore'], blue=header['blueScore'], pruning=header['pruningPoint'],
                    native=snapshot)
    start = sample(before)
    require(start['daa'] < first, 'saved ledger already entered release window')
    opened = None
    deadline = time.monotonic() + 180
    for count in range(1, 129):
        require(time.monotonic() < deadline, 'EXEC release-window time bound')
        view = step(before)
        block = block_read(clients[0], view['sink'], transactions=True)
        require(block['verboseData']['selectedParentHash'] == before['sink'], 'unexpected branch in release-window audit')
        check_inputs(block['transactions'])
        daa = block['header']['daaScore']
        if opened is None and first <= daa < end:
            opened = sample(view)
        if daa >= end:
            require(opened is not None, 'skipped release window')
            expired = sample(view)
            break
        before = view
    else:
        raise ValueError('EXEC release-window block bound')
    for peer in clock.peers.values():
        peer['child'].send_signal(signal.SIGINT)
    exits = [p['child'].wait(timeout=20) for p in clock.peers.values()]
    require(exits == [0] * 4, 'release-window shutdown failed')
    return dict(profile=saved['profile'], genesis=meta['genesis'], rules=meta['consensusParamsId'], close=anchor,
                start=start, opened=opened, expired=expired, verifierCut=cut, window=[first, end], blocksChecked=count,
                custodyJournals=len(original), publicationFeeInputs=len(reserved), nodeExitCodes=exits)
