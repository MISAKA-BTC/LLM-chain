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


def replay_producer_prefix(clock, clients, path, saved, expected):
    from palw_devnet_reorg import agreed
    from protected_historical_clock import HEARTBEAT_INTERVAL_MS
    from protected_private_registration_run import submit_retained_block, wait_until
    with path.open('rb') as stream:
        data = stream.read((2 << 20) + 1)
    require(len(data) <= 2 << 20, 'oversize producer regression prefix')
    prefix = json.loads(data)
    parent = saved['terminalSink']
    require(prefix['genesis'] == expected['genesisHash'] and prefix['rules'] == expected['consensusParamsId']
            and prefix['start'] == parent and 0 < len(prefix['blocks']) <= 16, 'wrong producer prefix')
    require((agreed(clients, expected) or {}).get('sink') == parent, 'producer replay is not at the saved tip')
    for block in prefix['blocks']:
        header = block['header']
        require(block['verboseData']['selectedParentHash'] == parent and header['powAlgoId'] == 8,
                'producer prefix is not a contiguous heartbeat history')
        timestamp = header['timestamp']
        require(0 <= timestamp - clock.current <= 2 * HEARTBEAT_INTERVAL_MS, 'prefix clock outside heartbeat interval')
        while clock.current < timestamp:
            clock.advance_to(min(timestamp, clock.current + HEARTBEAT_INTERVAL_MS))
        for client in clients:
            if client.call('getBlockDagInfo')['sink'] != header['hash']:
                submit_retained_block(client, block)
        parent = header['hash']
        wait_until(time.monotonic()+15, lambda: ((agreed(clients, expected) or {}).get('sink') == parent) or None)
    # Draw independently on the reproduced parent before permitting its successor.
    time.sleep(8)


def anchor_history(client, tip, claim):
    """Read the selected suffix and its merges from the pinned observed tip."""
    slot = claim['phaseDeadlineDaa']
    parent = tip
    seen = set()
    counts = {}
    attempts = []
    # A naturally matured close can be thousands of blocks beyond intake. Bound
    # the walk by the actual acceptance height and strict selected-parent descent.
    accepted_score = block_read(client, claim['acceptedBlock'])['header']['blueScore']
    height = 0
    child_score = None
    while True:
        if parent == claim['acceptedBlock']:
            require(child_score is None or accepted_score < child_score, 'invalid acceptance blue score')
            return dict(tip=tip, acceptedBlock=parent, slot=slot, selectedSuccessors=height,
                        distinctBlocks=len(seen), algorithmsAtOrAfterSlot=counts, attemptsAtOrAfterSlot=attempts)
        block = block_read(client, parent)
        score = block['header']['blueScore']
        require(score > accepted_score and (child_score is None or score < child_score),
                'accepted block is not on the observed selected-parent path')
        child_score = score
        verbose = block['verboseData']
        previous = verbose['selectedParentHash']
        merged = set(verbose['mergeSetBluesHashes'] + verbose['mergeSetRedsHashes']) - {previous, parent}
        for block_id in [parent, *sorted(merged)]:
            if block_id in seen:
                continue
            seen.add(block_id)
            header = (block if block_id == parent else block_read(client, block_id))['header']
            if header['daaScore'] >= slot:
                algo = header['powAlgoId']
                counts[algo] = counts.get(algo, 0) + 1
                if algo in (6, 9):
                    attempts.append(dict(block=block_id, daa=header['daaScore'], algo=algo, includedBy=parent))
        parent = previous
        height += 1


def observe_producer(clock, clients, seat, saved, expected, step, require_claim, panels):
    from palw_devnet_reorg import agreed
    txid, index = seat['bond'].split(':')
    facts = clients[-1].call('getPalwProducerFacts', dict(classId=seat['class'], bondTransactionId=txid,
                                                          bondIndex=int(index), withBond=True))
    require(facts['available'] and facts['bondKnown'] and facts['bondRegisteredPubkey'] == seat['publicKey'],
            'live producer key or bond differs from committed opening')
    entries = clients[-1].call('getUtxosByAddresses', dict(addresses=[seat['address']]))['entries']
    require(any(f"{u['outpoint']['transactionId']}:{u['outpoint']['index']}" == seat['fee'] for u in entries),
            'producer fee float missing')
    funded_panels = []
    for peer, panel in zip(clients, panels):
        txid, index = panel['bond'].split(':')
        active = peer.call('getPalwProducerFacts', dict(classId=panel['class'], bondTransactionId=txid,
                                                       bondIndex=int(index), withBond=True))
        status = peer.call('getPalwNodeStatus')
        require(active['available'] and active['bondKnown'] and active['bondRegisteredPubkey'] == panel['publicKey']
                and status['panelRunning'] and status['panelSubmitter'] and status['producerState'] == 'off',
                'independent panel seat is not funded and running')
        entries = peer.call('getUtxosByAddresses', dict(addresses=[panel['address']]))['entries']
        require(any(f"{u['outpoint']['transactionId']}:{u['outpoint']['index']}" == panel['fee'] for u in entries),
                'panel funding is unavailable')
        funded_panels.append(dict(bond=panel['bond'], fee=panel['fee'], operator=active['bondOperatorId']))
    if panels:
        require(len({facts['bondOperatorId'], *(p['operator'] for p in funded_panels)}) == 4, 'overlapping operator identities')
    observations = []
    accepted = None
    source_blue = block_read(clients[0], saved['terminalSink'])['header']['blueScore']
    deadline = time.monotonic() + (120 if require_claim else 50)
    while time.monotonic() < deadline:
        view = agreed(clients, expected)
        if not view:
            time.sleep(.2)
            continue
        rows = [c.call('getPalwClaims', dict(bond=seat['bond'], role='executor', includeTerminal=True, limit=64))
                for c in clients]
        status = clients[-1].call('getPalwNodeStatus')
        require(all(row['available'] and row['bondKnown'] for row in rows), 'claim ledger unavailable')
        ids = [{r['claimId'] for r in row['claims'] if not r['isFreePrompt']} for row in rows]
        common = set.intersection(*ids)
        observations.append(dict(sink=view['sink'], daa=view['virtualDaaScore'], claims=sorted(common),
                                 **{k: status.get(k) for k in ('producerState', 'producerReason', 'draws', 'producedBlocks')}))
        for claim in sorted(common):
            details = [json.loads(c.call('getPalwClaimDetail', dict(claimHex=claim))['viewJson']) for c in clients]
            if not all(d['tipBlock'] == view['sink'] for d in details):
                continue
            row = details[0]['claim']
            require(all(d['claim'] == row for d in details), 'different attempt rows at common tip')
            if row['acceptedBlueScore'] <= source_blue:
                continue
            require(row['claimId'] == claim and row['executorBond'] == seat['bond'] and row['classId'] == seat['class']
                    and not row['freePrompt'], 'attempt identity mismatch')
            require(all(block_read(c, row['acceptedBlock'])['header']['powAlgoId'] == 6 for c in clients),
                    'attempt carrier missing on peer')
            outputs = [c.call('getPalwDerivedArtifacts', dict(claimId=claim)) for c in clients]
            root = outputs[0]['outputRoot']
            require(len(bytes.fromhex(root)) == 64 and int(root, 16) != 0
                    and all(o['found'] and o['claimId'] == claim and o['outputRoot'] == root
                            and o['claimAcceptedBlock'] == row['acceptedBlock'] and o['executorPubkey'] == seat['publicKey']
                            for o in outputs), 'attempt output or executor differs across peers')
            capture = clock.directory.parent / 'db-3/misaka-testnet-12/palw-retention' / (claim + '.material')
            digest = hashlib.sha256()
            with capture.open('rb') as stream:
                for chunk in iter(lambda: stream.read(1 << 20), b''):
                    digest.update(chunk)
                size = stream.tell()
            require(size > 0, 'producer capture is empty')
            accepted = dict(tip=view['sink'], claim=row, gateCGoverns=details[0]['gateCGoverns'],
                            outputRoot=root, retainedBytes=size, retainedSha256=digest.hexdigest())
            break
        if accepted or (not require_claim and len(observations) >= 12):
            break
        step(view)
        # Allow independent buckets on a stable template before the next heartbeat.
        time.sleep(12 if require_claim else 1)
    require(observations, 'no common selected view before deadline')
    phases = []
    anchor_draws = []
    history = None
    if panels and accepted:
        claim = accepted['claim']['claimId']
        until = time.monotonic() + 90
        for _ in range(64):
            if time.monotonic() >= until:
                break
            view = agreed(clients, expected)
            if not view:
                time.sleep(.2)
                continue
            details = [json.loads(c.call('getPalwClaimDetail', dict(claimHex=claim))['viewJson']) for c in clients]
            if any(d['tipBlock'] != view['sink'] for d in details):
                continue
            row = details[0]['claim']
            require(all(d['claim'] == row for d in details), 'independent panels disagree on claim progress')
            item = dict(tip=view['sink'], daa=details[0]['tipDaa'], phase=row['phase'], seats=row['seats'],
                        deadline=row['phaseDeadlineDaa'], bindBackstopDaa=details[0]['bindBackstopDaa'],
                        g14PanelSeed=details[0].get('g14PanelSeed'), reason=row['voidReason'], certification=row['securityCertification'])
            if not phases or item['phase'] != phases[-1]['phase']:
                phases.append(item)
            if row['phase'] in ('voided', 'final'):
                break
            # Once the slot opens, leave the selected parent stable for ordinary
            # producer draws. A heartbeat can otherwise invalidate each template.
            slot = row['phaseDeadlineDaa']
            if (row['phase'] == 'provisional' and slot is not None and details[0]['tipDaa'] >= slot
                    and len(anchor_draws) < 4 and all(d['parent'] != view['sink'] for d in anchor_draws)):
                status = clients[-1].call('getPalwNodeStatus')
                start = time.monotonic()
                stop = min(until, start + 10)
                new_tip = None
                while time.monotonic() < stop:
                    latest = agreed(clients, expected)
                    if latest and latest['sink'] != view['sink']:
                        new_tip = latest['sink']
                        break
                    time.sleep(.2)
                after = clients[-1].call('getPalwNodeStatus')
                anchor_draws.append(dict(parent=view['sink'], daa=details[0]['tipDaa'], slot=slot, successor=new_tip,
                                         seconds=round(time.monotonic() - start, 2), drawsBefore=status['draws'],
                                         drawsAfter=after['draws'], reason=after.get('producerReason')))
                if new_tip or time.monotonic() >= until:
                    continue
            step(view)
        require(phases, 'no common claim detail observed after panel startup')
        if phases[-1] != item:
            phases.append(item)
        history = anchor_history(clients[0], phases[-1]['tip'], accepted['claim'])
    for p in clock.peers.values():
        p['child'].send_signal(signal.SIGINT)
    codes = [p['child'].wait(timeout=20) for p in clock.peers.values()]
    require(codes == [0] * 4, 'producer peer shutdown failed')
    return dict(**expected, source=saved['terminalSink'], bond=seat['bond'], fee=seat['fee'], feeObserved=True,
                facts={k: facts[k] for k in ('classId', 'chainPoint', 'pwu', 'epochBudgetBlocks', 'notReadyReason')},
                observations=observations, acceptedAttempt=accepted, independentPanels=funded_panels, claimProgress=phases,
                anchorDraws=anchor_draws, anchorHistory=history, nodeExitCodes=codes)
