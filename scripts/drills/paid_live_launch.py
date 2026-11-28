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


def storage_cut(paid, clients, tip):
    request = dict(processMetrics=False, connectionMetrics=False, bandwidthMetrics=False, consensusMetrics=True,
                   storageMetrics=True, customMetrics=False)
    rows = []
    for peer in clients:
        if peer.call('getBlockDagInfo')['sink'] != tip:
            raise ContextMoved('storage observation started at a different tip')
        metrics = peer.call('getMetrics', request)
        counters = metrics['consensusMetrics']
        rows.append(dict(peer=peer.call('getInfo')['p2pId'],
                         managedAllocatedBytes=metrics['storageMetrics']['storageSizeBytes'],
                         processedBlocks=counters['nodeBodiesProcessedCount'],
                         processedTransactions=counters['nodeTransactionsProcessedCount']))
        if peer.call('getBlockDagInfo')['sink'] != tip:
            raise ContextMoved('selected tip changed during storage observation')
    return dict(tip=tip, volumeFreeBytes=shutil.disk_usage(paid.work).free, nodes=rows)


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
    run_configured(paid, clients, reader, config, directory=trial, advance=advance, phase='before_settlement_observation',
                   awarded_claim=final['claim'])
    close = json.loads((trial / 'close-submitted.json').read_text())['packet']
    packet = json.loads((trial / 'final-submitted.json').read_text())['packet']
    fields = Namespace(reader=reader, config=config, profile='fow1-paid-qf1-v1', ports=ports, claim=final['claim'],
                       attempt=final['attempt'], work=final['work'], model=close['class'], reservation=packet['reservation'])
    # The second selected child commits the state after a possible one-block fill retry.
    for index in range(paid.job['max_blocks']):
        paid.check()
        advance(None)
        if index == 0:
            continue
        try:
            observed = observe(fields)
        except AwaitingSettlement:
            continue
        require(observed['award']['awardBlock'] == relay['awardBlock'], 'settlement identifies a different award')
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
