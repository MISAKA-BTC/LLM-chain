"""Carry the paid Final through first relay and settlement on the same running peers."""
from paid_profiles import PAID_FAST, paid_profile
from argparse import Namespace
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import NamedTemporaryFile
from time import monotonic, sleep

from check_moe3_award import AwaitingSettlement, observe
from paid_legacy_duty import run_configured
from paid_moe3_service import authorize
from paid_moe3_source import capture, publish
from protected_claim_observation import block_read, chain_read, hash64, require
from rfc12_acceptance_observe import ContextMoved
from stage_moe3_award import stage
from submit_moe3_award import submit


@contextmanager
def pinned_turn(path, parent):
    with NamedTemporaryFile(dir=path.parent) as tmp:
        tmp.write(hash64(parent).encode('ascii'))
        tmp.flush()
        os.link(tmp.name, path)
        try:
            yield
        finally:
            path.unlink()


def data_directories(paid):
    """Identify each in-place ledger across changes of process ID and RPC port."""
    result = []
    for i in range(3):
        markers = list((paid.data_root / f'db-{i}').glob('*/datadir/meta/CURRENT'))
        require(len(markers) == 1, 'cannot identify paid node data directory')
        stat = markers[0].parent.parent.stat()
        result.append(dict(device=stat.st_dev, inode=stat.st_ino))
    require(len({(d['device'], d['inode']) for d in result}) == 3, 'paid peers share a data directory')
    return result


def storage_cut(paid, clients, tip):
    request = dict(processMetrics=False, connectionMetrics=False, bandwidthMetrics=False, consensusMetrics=True,
                   storageMetrics=True, customMetrics=False)
    rows = []
    require(len(clients) == 3, 'paid storage sampling requires all three peers')
    for peer, directory in zip(clients, data_directories(paid)):
        if peer.call('getBlockDagInfo')['sink'] != tip:
            raise ContextMoved('storage observation started at a different tip')
        metrics = peer.call('getMetrics', request)
        counters = metrics['consensusMetrics']
        rows.append(dict(peer=peer.call('getInfo')['p2pId'], dataDirectory=directory,
                         managedAllocatedBytes=metrics['storageMetrics']['storageSizeBytes'],
                         processedBlocks=counters['nodeBodiesProcessedCount'],
                         processedTransactions=counters['nodeTransactionsProcessedCount']))
        if peer.call('getBlockDagInfo')['sink'] != tip:
            raise ContextMoved('selected tip changed during storage observation')
    return dict(tip=tip, volumeFreeBytes=shutil.disk_usage(paid.work).free, nodes=rows)


def recover_paid_captures(paid, peer):
    """Re-offer the original signed carrier only if its claim and mempool entry are absent."""
    for name in ('earlier', 'held'):
        slot = paid.data_root / 'paid-freeprompt' / name
        if not slot.exists():
            continue
        claim = hash64((slot / 'claim').read_text())
        source = slot / (claim + '.material')
        require(source.is_file() and 4 < source.stat().st_size <= 64 << 20, 'missing original in durable slot')
        with source.open('rb') as file:
            require(file.read(4) == b'FPC1', 'invalid original in durable slot')
        detail = peer.call('getPalwClaimDetail', {'claimHex': claim})
        require(detail['available'], 'cannot determine acceptance for saved canonical carrier')
        if detail['found']:
            continue
        packet = json.loads((slot / 'signed-transaction.json').read_text())
        txid = hash64(packet['id'])
        def pending():
            try:
                entry = peer.call('getMempoolEntry', dict(transactionId=txid, includeOrphanPool=False, filterTransactionPool=False))
            except RuntimeError as error:
                if 'not found' in str(error):
                    return False
                raise
            require(entry['mempoolEntry']['transaction']['verboseData']['transactionId'] == txid, 'saved carrier ID mismatch')
            return True
        original = paid.data_root / 'db-0/misaka-testnet-12/palw-retention' / source.name
        original.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(source, original)
        except FileExistsError:
            import filecmp
            require(source.samefile(original) or filecmp.cmp(source, original, shallow=False), 'canonical original changed')
        if not pending():
            try:
                sent = peer.call('submitTransaction', dict(transaction=packet['transaction'], allowOrphan=False))
            except RuntimeError as error:
                if f'transaction {txid} was already accepted by the consensus' not in str(error) and not pending():
                    raise
            else:
                require(sent['transactionId'] == txid, 'saved canonical carrier changed on replay')


def paid_capture_cut(paid, clients, tip, names=('held', 'earlier')):
    """Record the same two accepted originals across peers. Rust verifies pin/expiry and roots."""
    root = paid.data_root / 'paid-freeprompt'
    rows = []
    for name in names:
        slot = root / name
        if not (slot / 'claim').is_file():
            return None
        claim = hash64((slot / 'claim').read_text())
        material = slot / (claim + '.material')
        require(material.is_file(), 'durable FreePrompt slot is missing its original')
        details = [c.call('getPalwClaimDetail', {'claimHex': claim}) for c in clients]
        if not all(d['available'] and d['found'] for d in details):
            return None
        views = [json.loads(d['viewJson']) for d in details]
        if any(v['tipBlock'] != tip for v in views):
            return None
        first = views[0]
        row = first['claim']
        require(all(v['claim'] == row and v['courtClocks'] == first['courtClocks'] for v in views)
                and row['freePrompt'] is True and row['claimId'] == claim, 'peer FreePrompt acceptance differs')
        rows.append(dict(claim=claim, path=str(material.resolve(strict=True)), acceptedBlock=row['acceptedBlock'],
                         classId=row['classId'], phase=row['phase'], acceptedDaa=row['acceptedDaa'],
                         traceRetentionDaa=first['courtClocks']['traceRetentionDaa'], originalMtimeNs=material.stat().st_mtime_ns))
    require(len({r['claim'] for r in rows}) == len(rows), 'reused canonical claim')
    return dict(tip=tip, materials=rows)


def paid_gc_origin(clients, bonds, tip):
    """Read a pruned producer's ordinary accepted claim at a common selected tip."""
    for bond in bonds:
        listing = clients[0].call('getPalwClaims', dict(bond=bond, role='executor', includeTerminal=True, limit=64))
        require(listing['available'] and listing['bondKnown'], 'ordinary producer ledger unavailable')
        claims = [r for r in listing['claims'] if r['isFreePrompt']]
        if not claims:
            continue
        claim = hash64(max(claims, key=lambda r: (r['acceptedDaa'], r['claimId']))['claimId'])
        responses = [c.call('getPalwClaimDetail', dict(claimHex=claim)) for c in clients]
        if not all(r['available'] and r['found'] for r in responses):
            continue
        details = [json.loads(r['viewJson']) for r in responses]
        if any(d['tipBlock'] != tip for d in details):
            continue
        row, clocks = details[0]['claim'], details[0]['courtClocks']
        require(all(d['claim'] == row and d['courtClocks'] == clocks for d in details)
                and row['freePrompt'] is True and row['claimId'] == claim and row['executorBond'] == bond,
                'different native ordinary claim at the GC origin')
        header = block_read(clients[0], tip)['header']
        origin = dict(claim=claim, acceptedBlock=hash64(row['acceptedBlock']), acceptedDaa=row['acceptedDaa'],
                      executorBond=bond, classId=hash64(row['classId']), traceRetentionDaa=clocks['traceRetentionDaa'],
                      observedTip=tip, observedDaa=header['daaScore'], observedHeaderRoot=hash64(header['palwStateRoot']))
        if all(c.call('getBlockDagInfo')['sink'] == tip for c in clients):
            return origin
    return None


def check_gc_lineage(archive, origin, tip, completion=None):
    # The claim can retire normally. Recheck the immutable headers on the
    # archive's selected chain; the observation and acceptance must both survive.
    for key in dict.fromkeys([origin['acceptedBlock'], origin['observedTip'], *([completion] if completion else [])]):
        block = block_read(archive, key)
        require(block['verboseData']['isChainBlock'], 'GC origin or observed cycles left selected history')
        if key == origin['observedTip']:
            require(block['header']['daaScore'] == origin['observedDaa']
                    and block['header']['palwStateRoot'] == origin['observedHeaderRoot'], 'GC origin header changed')
    require(archive.call('getBlockDagInfo')['sink'] == tip, 'selected tip moved during GC lineage read')


def wait_for_paid_gc(paid, clients, expected, blocks, advance):
    """Keep producing on this ledger until both pruned nodes record two real material GC periods."""
    from check_pruned_retention_cycles import paid_material_cycles
    trial = paid.work / 'paid-final'
    logs = [paid.work / 'clock' / f'peer-{i}.log' for i in (1, 2)]
    peers = [c.call('getInfo')['p2pId'] for c in clients[1:]]
    bootstrap = (paid.checkpoint or {}).get('bootstrap') or json.loads((paid.work / 'paid-bootstrap.json').read_bytes())
    bonds = bootstrap['verifierBonds'][6:8]
    require(len(set(bonds)) == 2, 'missing independent ordinary GC producers')
    origin = None
    next_read = 0
    previous = (paid.checkpoint or {}).get('state', {}).get('relayReports', [])
    saved = [Path(directory) / 'live-material-gc.json' for directory in previous]
    for prior in saved:
        if not prior.is_file():
            continue
        report = json.loads(prior.read_bytes())
        require(report['genesis'] == expected['genesisHash'] and report['params'] == expected['consensusParamsId']
                and report['dataDirectories'] == data_directories(paid) and report['cycles']['passed'],
                'completed GC observation belongs to another stopped ledger')
        source = Path(report['logTrial'])
        require(source in map(Path, previous) and source.name == 'paid-final'
                and json.loads((source / 'live-material-gc.json').read_bytes()) == report,
                'GC observation cites a trial outside the paid relay lineage')
        tip = clients[0].call('getBlockDagInfo')['sink']
        check_gc_lineage(clients[0], report['origin'], tip, report['tip'])
        publish(trial / 'live-material-gc.json', report)
        return report
    for _ in blocks:
        paid.check()
        tip = clients[0].call('getBlockDagInfo')['sink']
        if origin is None:
            origin = paid_gc_origin(clients, bonds, tip)
            if origin:
                start = origin['acceptedDaa']
                period = origin['traceRetentionDaa'] - start
                require(start >= 0 and period > 0, 'ordinary native claim lacks a retention period')
        if origin and monotonic() >= next_read:
            height = block_read(clients[0], tip)['header']['daaScore']
            if height >= origin['traceRetentionDaa'] + 1 + 2 * period:
                report = paid_material_cycles(logs, expected['genesisHash'], expected['consensusParamsId'],
                                              peers, start, period)
                if report['passed']:
                    check_gc_lineage(clients[0], origin, tip)
                    measured = dict(tip=tip, completionDaa=height, origin=origin, logTrial=str(trial.resolve()),
                                    dataDirectories=data_directories(paid),
                                    genesis=expected['genesisHash'], params=expected['consensusParamsId'], cycles=report)
                    publish(trial / 'live-material-gc.json', measured)
                    return measured
                next_read = monotonic() + 5
        advance(None)
    raise TimeoutError('two observed material GC periods did not complete within the paid block budget')


def first_relay(paid, clients, reader, config, directory, ports, expected, advance, final):
    trial = paid.work / 'paid-final'
    publish(trial / 'settlement-duty-policy.json', duty_policy(paid))
    publish(trial / 'storage-at-final.json', storage_cut(paid, clients, final['selectedChild']))
    run_configured(paid, clients, reader, config, directory=trial, advance=advance, phase='before_service',
                   awarded_claim=final['claim'])
    service = authorize(paid, clients, reader, config, advance)
    publish(trial / 'service-plan.json', service)

    @contextmanager
    def funding_turn(parent):
        require(parent == service['selectedParent'], 'selected parent moved after service plan confirmation')
        with pinned_turn(directory / 'floor-parent', parent):
            yield

    def seconds_left():
        paid.check()
        return max(1, int(paid.deadline - monotonic()))

    source = capture(Namespace(profile=paid_profile(paid.job), final_dir=trial, reader=reader, config=config, output=trial / 'funding-block.json',
                               permit=directory / 'source-request.json', ports=ports, timeout=seconds_left()),
                     held_budget=paid.check, floor_turn=funding_turn)['source']
    daa = block_read(clients[0], source)['header']['daaScore']
    require(service['firstDaa'] <= daa <= service['lastDaa'], 'funded source fell outside the signed service period')
    staged = stage(Namespace(profile=paid_profile(paid.job), trial=trial, source=source, request=config / 'paid/award.json', port=ports[0],
                             fixture=reader, config=config, packet=trial / 'award-packet.json', timeout=seconds_left()))
    publish(trial / 'award-staged.json', staged)
    signed = directory / 'signed-award.json'
    with pinned_turn(directory / 'award-parent', source), pinned_turn(directory / 'floor-parent', source):
        while not signed.exists():
            paid.check()
            require(all(c.call('getBlockDagInfo')['sink'] == source for c in clients), 'funding tip changed before export')
            sleep(0.1)
    relay = submit(Namespace(block=signed, source=source, genesis=expected['genesisHash'],
                             params=expected['consensusParamsId'], ports=ports))
    publish(trial / 'relay.json', relay)
    return source, relay


def recover_relay(paid, clients, expected, final, trial):
    from paid_qf1_run import published_ids, signed_carrier

    def read(name):
        return json.loads((trial / name).read_bytes())

    relay = read('relay.json')
    source, award = hash64(relay['source']), hash64(relay['awardBlock'])
    signed = json.loads((trial.parent / 'clock/signed-award.json').read_bytes())
    funding = read('funding-block.json')
    final_block = read('final-block.json')
    staged = read('award-staged.json')
    packet = read('award-packet.json')
    result = packet['result']
    source_parent = funding['verboseData']['selectedParentHash']
    require(read('result.json') == final and relay['report']['type'] == 'success'
            and relay['genesis'] == final['genesis'] == expected['genesisHash']
            and relay['consensusParamsId'] == expected['consensusParamsId']
            and signed['header']['hash'] == award and funding['header']['hash'] == source
            and final_block['header']['hash'] == final['finalBlock']
            and packet['close'] == final['close'] and packet['attempt'] == staged['attempt'] == final['attempt']
            and result['sourceParent'] == source_parent and result['source'] == staged['source'] == source
            and result['claim'] == staged['claim'] == final['claim'] and result['work'] == final['work']
            and len(staged['transactionIds']) == 3 and staged['transactionIds'] == result['transactionIds'],
            'retained first relay does not belong to the paid Final')
    tip = hash64(clients[0].call('getBlockDagInfo')['sink'])
    budget = paid.checkpoint.get('bootstrap', {}).get('maxTotalBlue', paid.job['max_blocks'])
    require(len({peer.call('getInfo')['p2pId'] for peer in clients}) == len(clients) == 3,
            'first relay recovery needs three distinct reopened nodes')
    for index, peer in enumerate(clients):
        paid.check()
        status = peer.call('getPalwNodeStatus')
        require(peer.call('getBlockDagInfo')['sink'] == tip and status['pruningImportStable']
                and status['genesisHash'] == relay['genesis'] and status['consensusParamsId'] == relay['consensusParamsId'],
                'reopened award peer or selected tip differs')
        path = chain_read(peer, final['finalBlock'], budget, tip=tip,
                          include_transactions=False)['addedChainBlockHashes']
        require(final['selectedChild'] in path and source in path and award in path
                and path.index(final['selectedChild']) < path.index(source) and path.index(award) == path.index(source) + 1,
                'retained Final and first relay are outside the same selected history')
        for original in (final_block, funding, signed):
            key = original['header']['hash']
            body = peer.call('getBlock', dict(hash=key, includeTransactions=True))['block']
            verbose = body['verboseData']
            require(verbose['hash'] == key and verbose['isChainBlock'] and body['header'] == original['header'],
                    'selected header differs from the retained first relay history')
            if original is signed:
                require(verbose['selectedParentHash'] == source, 'selected award has a different funding parent')
            if verbose['isHeaderOnly']:
                require(index != 0 and not body['transactions'], 'archival body unavailable or header-only reply has transactions')
                continue
            require(list(map(signed_carrier, body['transactions'])) == list(map(signed_carrier, original['transactions']))
                    and body.get('evmPayload') == original.get('evmPayload'), 'selected body differs from retained signed history')
            if original is signed:
                require(published_ids(result['transactions'], body['transactions']) == staged['transactionIds'],
                        'selected award carries different funded transactions')
        require(peer.call('getBlockDagInfo')['sink'] == tip, 'tip moved during first-relay verification')
    return source, relay


def duty_policy(paid):
    duties = []
    for duty in paid.job.get('legacy_duties', []):
        request = duty['request']
        if isinstance(request, str):
            path = Path(request)
            require(path.is_absolute() and path.stat().st_size <= 65536, 'invalid legacy duty request file')
            request = json.loads(path.read_bytes())
        duties.append(dict(duty, request=request))
    return dict(duties=duties, **{k: paid.job[k] for k in ('legacy_retirement', 'legacy_market_seed_cap_sompi')
                                  if k in paid.job})


def settlement_duties(paid, clients, reader, config, trial, previous, advance, final, paid_before):
    import hashlib

    policy = duty_policy(paid)
    names = [d['name'] for d in policy['duties'] if d['phase'] == 'before_settlement_observation']
    files = [f'legacy-{name}{suffix}' for name in names for suffix in ('-request.json', '.jsonl', '-result.json')]
    if 'legacy_retirement' in policy:
        files.append('live-retirement.json')
    if 'legacy_market_seed_cap_sompi' in policy:
        files.append('legacy-market.json')
    policy_file = previous[0] / 'settlement-duty-policy.json' if previous else None
    if policy_file and policy_file.exists():
        require(json.loads(policy_file.read_bytes()) == policy, 'optional paid job duties changed on restart')
    if not files:
        return
    reward = dict(claim=final['claim'], attempt=final['attempt'], work=final['work'])
    receipts = [p for p in previous if (p / 'settlement-duties-complete.json').is_file()]
    if receipts:
        saved = json.loads((receipts[0] / 'settlement-duties-complete.json').read_bytes())
        require(all(json.loads((p / 'settlement-duties-complete.json').read_bytes()) == saved for p in receipts)
                and saved['job'] == reward and saved['policy'] == policy and set(saved['files']) == set(files),
                'completed duty record differs from the retained job')
        for peer in clients:
            require(block_read(peer, saved['tip'])['verboseData']['isChainBlock'], 'completed duty cut left selected history')
        for name in files:
            src = receipts[0] / name
            require(hashlib.sha256(src.read_bytes()).hexdigest() == saved['files'][name], 'completed duty evidence changed')
            with (trial / name).open('xb') as dest, src.open('rb') as stream:
                shutil.copyfileobj(stream, dest)
        publish(trial / 'settlement-duties-complete.json', saved)
        return
    require(not any((p / name).exists() for p in previous for name in [*files, 'settlement-duties-started.json'])
            and (not paid_before or policy_file.is_file()),
            'previous optional duty submission has no durable completion receipt')
    held_source = {}
    if any(d.get('attest_held_original') for d in policy['duties']):
        # The normal producer opens this bounded slot only after the earlier
        # original can be released. A restart while waiting has no duty to repeat.
        (paid.data_root / 'paid-freeprompt/held-requested').touch(exist_ok=True)
        for step in range(paid.job['max_blocks'] + 1):
            paid.check()
            tip = clients[0].call('getBlockDagInfo')['sink']
            captures = paid_capture_cut(paid, clients, tip)
            if captures is not None:
                held = captures['materials'][0]
                require(hash64(held['claim']) != final['claim'], 'held Gate C claim equals the paid award')
                held_source['held_original'] = held
                break
            require(step < paid.job['max_blocks'], 'held Gate C original exceeded the block budget')
            advance(None)
    publish(trial / 'settlement-duties-started.json', reward)
    run_configured(paid, clients, reader, config, directory=trial, advance=advance, phase='before_settlement_observation',
                   awarded_claim=final['claim'], **held_source)
    tips = {c.call('getBlockDagInfo')['sink'] for c in clients}
    require(len(tips) == 1, 'duty completion needs one agreed tip')
    publish(trial / 'settlement-duties-complete.json', dict(job=reward, policy=policy, tip=tips.pop(),
            files={name: hashlib.sha256((trial / name).read_bytes()).hexdigest() for name in files}))


def finish(paid, clients, reader, config, directory, ports, expected, advance, final):
    trial = paid.work / 'paid-final'
    state = (paid.checkpoint or {}).get('state', {})
    previous = [Path(p) for p in state.get('relayReports', [])]
    if 'relayTrial' in state:
        old = Path(state['relayTrial'])
        require(previous and previous[0] == old, 'missing first relay lineage')
        source, relay = recover_relay(paid, clients, expected, final, old)
        tip = clients[0].call('getBlockDagInfo')['sink']
        reopened = dict(storage_cut(paid, clients, tip), ports=ports)
        first = json.loads((old / 'storage-at-final.json').read_bytes())
        require([n['peer'] for n in first['nodes']] == relay['nodeIds']
                and [n['dataDirectory'] for n in first['nodes']] == [n['dataDirectory'] for n in reopened['nodes']],
                'first relay and settlement recovery belong to different ledger directories')
        publish(trial / 'storage-at-reopen.json', reopened)
    else:
        source, relay = first_relay(paid, clients, reader, config, directory, ports, expected, advance, final)
    close = json.loads((trial / 'close-submitted.json').read_text())['packet']
    packet = json.loads((trial / 'final-submitted.json').read_text())['packet']
    fields = Namespace(reader=reader, config=config, profile=paid_profile(paid.job), ports=ports, claim=final['claim'],
                       attempt=final['attempt'], work=final['work'], model=close['class'], reservation=packet['reservation'])
    # The second selected child commits the state after a possible one-block fill retry.
    blocks = iter(range(paid.job['max_blocks']))
    receipts = [p / 'payment-acceptance.json' for p in previous if (p / 'payment-acceptance.json').is_file()]
    if receipts:
        early = json.loads(receipts[0].read_bytes())
        require(all(json.loads(p.read_bytes()) == early for p in receipts)
                and early['award']['awardBlock'] == relay['awardBlock'] and early['award']['source'] == source
                and early['dataDirectories'] == data_directories(paid), 'retained payment acceptance changed')
        publish(trial / 'payment-acceptance.json', early)
    else:
        for index in blocks:
            paid.check()
            advance(None)
            if index == 0:
                continue
            try:
                early = observe(fields, payments_only=True)
            except AwaitingSettlement:
                continue
            require(early['award']['awardBlock'] == relay['awardBlock'] and early['award']['source'] == source,
                    'payment identifies a different award')
            early['dataDirectories'] = data_directories(paid)
            publish(trial / 'payment-acceptance.json', early)
            break
        else:
            raise TimeoutError('service payments were not accepted within the block budget')

    if receipts and (any(d['phase'] == 'before_settlement_observation' for d in paid.job.get('legacy_duties', []))
                     or 'legacy_retirement' in paid.job or 'legacy_market_seed_cap_sompi' in paid.job):
        # An optional duty can spend another fee input. Establish that its
        # preceding payment has already occurred before entering that phase.
        from check_moe3_award import read_state, recheck_payment_edges
        tip = clients[0].call('getBlockDagInfo')['sink']
        _, award = read_state(fields, clients, tip, '--read-moe3-award',
                              [fields.claim, fields.attempt, fields.work, fields.model, fields.reservation])
        recheck_payment_edges(clients, tip, award, early)
    measured = None
    if paid_profile(paid.job) == PAID_FAST:
        # Preserve an active workload until GC evidence is complete; retirement can
        # end a producer's model. Take the late, still-held original only afterwards.
        measured = wait_for_paid_gc(paid, clients, expected, blocks, advance)
    settlement_duties(paid, clients, reader, config, trial, previous, advance, final, bool(receipts))
    # Only request the second original after the paid award has relayed. The
    # producer checks acceptance and release of the earlier claim before signing.
    captures = paid.data_root / 'paid-freeprompt'
    if measured:
        # Begin both evidentiary obligations only after settlement is observable,
        # so the older row still exists when the stopped janitor verifies its roots.
        for _ in blocks:
            paid.check()
            try:
                ready = observe(fields, early=early, data_directories=data_directories(paid))
            except AwaitingSettlement:
                advance(None)
                continue
            check_gc_lineage(clients[0], measured['origin'], ready['selectedTip'], measured['tip'])
            (captures / 'earlier-requested').touch(exist_ok=True)
            break
        else:
            raise TimeoutError('settlement not observable before evidentiary captures')
    (captures / 'held-requested').touch(exist_ok=True)
    for iteration in blocks:
        paid.check()
        if not receipts or iteration > 0:
            advance(None)
        tip = clients[0].call('getBlockDagInfo')['sink']
        captures_at_tip = paid_capture_cut(paid, clients, tip)
        if captures_at_tip is None:
            continue
        try:
            observed = observe(fields, early=early, data_directories=data_directories(paid))
        except AwaitingSettlement:
            continue
        require(observed['selectedTip'] == tip, 'capture and settlement selected tips differ')
        if measured:
            check_gc_lineage(clients[0], measured['origin'], tip, measured['tip'])
            require(measured['completionDaa'] <= min(r['acceptedDaa'] for r in captures_at_tip['materials']),
                    'evidentiary capture predates the completed GC cycles')
            captures_at_tip['gcOriginTip'] = measured['origin']['observedTip']
            captures_at_tip['gcCompletionTip'] = measured['tip']
        publish(trial / 'freeprompt-originals.json', captures_at_tip)
        publish(trial / 'storage-at-settlement.json', storage_cut(paid, clients, observed['selectedTip']))
        publish(trial / 'settlement.json', observed)
        return dict(source=source, awardBlock=relay['awardBlock'], selectedTip=observed['selectedTip'])
    raise TimeoutError('service outputs or settlement frontier did not complete within the block budget')


def stopped_handoff(paid, final, reader):
    # Forced cleanup can leave readable DBs but does not establish a clean stopped handoff.
    exits = json.loads((paid.work / 'clock/peer-exits.json').read_text())
    require(exits == {f'peer-{i}': dict(exitCode=0, forced=False) for i in range(3)},
            'paid handoff requires three clean node exits')
    databases = []
    for i in range(3):
        files = list((paid.data_root / f'db-{i}').glob('*/datadir/meta/CURRENT'))
        require(len(files) == 1, f'cannot identify the stopped network management DB for peer {i}')
        databases.append(files[0].parent.parent)
    claim, launch = final['result']['claim'], final['launch']
    paid.check()
    raw = subprocess.check_output([reader, '--compare-virtual-utxos', '--paid-handoff-datadirs', paid.data_root / 'config',
                                   '1f' * 32, claim, launch['awardBlock'], launch['selectedTip'], *databases],
                                  timeout=max(1, paid.deadline - monotonic()))
    evidence = json.loads(raw)
    observed = json.loads((paid.work / 'paid-final/settlement.json').read_text())
    handoff = evidence['handoff']
    require(evidence['matchingPeers'] == 3 and evidence['utxoRows'] > 0
            and evidence['selectedTip'] == handoff['tip'] == launch['selectedTip'] == observed['selectedTip']
            and handoff['profile'] == paid_profile(paid.job)
            and handoff['claim'] == claim == observed['award']['claim']
            and handoff['awardBlock'] == launch['awardBlock'] == observed['award']['awardBlock']
            and handoff['genesis'] == final['result']['genesis'] == observed['award']['genesisHash']
            and handoff['consensusParamsId'] == observed['award']['consensusParamsId']
            and evidence['settlementParent'] == {k: observed['carriage'][k] for k in ('parent', 'root')},
            'stopped three-peer cut differs from settlement')
    publish(paid.work / 'paid-final/stopped.json', evidence)
