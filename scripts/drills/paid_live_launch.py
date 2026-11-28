"""Carry the paid Final through first relay and settlement on the same running peers."""
from argparse import Namespace
from contextlib import contextmanager
import json
import os
import shutil
import subprocess
from tempfile import NamedTemporaryFile
from time import monotonic, sleep

from check_moe3_award import AwaitingSettlement, observe
from paid_legacy_duty import run_configured
from paid_moe3_service import authorize
from paid_moe3_source import capture, publish
from protected_claim_observation import block_read, hash64, require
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


def paid_capture_cut(paid, clients, tip):
    """Record the same two accepted originals across peers. Rust verifies pin/expiry and roots."""
    root = paid.data_root / 'paid-freeprompt'
    rows = []
    for name in ('held', 'earlier'):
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
    require(rows[0]['claim'] != rows[1]['claim'], 'reused canonical claim')
    return dict(tip=tip, materials=rows)


def finish(paid, clients, reader, config, directory, ports, expected, advance, final):
    trial = paid.work / 'paid-final'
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

    source = capture(Namespace(final_dir=trial, reader=reader, config=config, output=trial / 'funding-block.json',
                               permit=directory / 'source-request.json', ports=ports, timeout=seconds_left()),
                     held_budget=paid.check, floor_turn=funding_turn)['source']
    daa = block_read(clients[0], source)['header']['daaScore']
    require(service['firstDaa'] <= daa <= service['lastDaa'], 'funded source fell outside the signed service period')
    staged = stage(Namespace(trial=trial, source=source, request=config / 'paid/award.json', port=ports[0],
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
    close = json.loads((trial / 'close-submitted.json').read_text())['packet']
    packet = json.loads((trial / 'final-submitted.json').read_text())['packet']
    fields = Namespace(reader=reader, config=config, profile='fow1-paid-qf1-v1', ports=ports, claim=final['claim'],
                       attempt=final['attempt'], work=final['work'], model=close['class'], reservation=packet['reservation'])
    # The second selected child commits the state after a possible one-block fill retry.
    blocks = iter(range(paid.job['max_blocks']))
    for index in blocks:
        paid.check()
        advance(None)
        if index == 0:
            continue
        try:
            early = observe(fields, payments_only=True)
        except AwaitingSettlement:
            continue
        require(early['award']['awardBlock'] == relay['awardBlock'], 'payment identifies a different award')
        publish(trial / 'payment-acceptance.json', early)
        break
    else:
        raise TimeoutError('service payments were not accepted within the block budget')

    run_configured(paid, clients, reader, config, directory=trial, advance=advance, phase='before_settlement_observation',
                   awarded_claim=final['claim'])
    # Only request the second original after the paid award has relayed. The
    # producer checks acceptance and release of the earlier claim before signing.
    captures = paid.data_root / 'paid-freeprompt'
    (captures / 'held-requested').touch(exist_ok=True)
    for _ in blocks:
        paid.check()
        advance(None)
        tip = clients[0].call('getBlockDagInfo')['sink']
        captures_at_tip = paid_capture_cut(paid, clients, tip)
        if captures_at_tip is None:
            continue
        try:
            observed = observe(fields, early=early)
        except AwaitingSettlement:
            continue
        require(observed['selectedTip'] == tip, 'capture and settlement selected tips differ')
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
            and handoff['claim'] == claim == observed['award']['claim']
            and handoff['awardBlock'] == launch['awardBlock'] == observed['award']['awardBlock']
            and handoff['genesis'] == final['result']['genesis'] == observed['award']['genesisHash']
            and handoff['consensusParamsId'] == observed['award']['consensusParamsId']
            and evidence['settlementParent'] == {k: observed['carriage'][k] for k in ('parent', 'root')},
            'stopped three-peer cut differs from settlement')
    publish(paid.work / 'paid-final/stopped.json', evidence)
