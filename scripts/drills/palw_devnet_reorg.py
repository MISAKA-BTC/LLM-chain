"""Exercise a real selected-chain reorg in cold copies of a private TFO3 snapshot."""
import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from misaka_wrpc_json import PaidPeerRpc, WsRpc
from palw_devnet import peers
from palw_devnet_volume import S3_FREE_FLOOR, volume_writer
from palw_devnet_run import latest
from palw_devnet_spent import check_consumed
from palw_devnet_snapshot import copy_stopped_tree, inventory
from protected_claim_observation import block_read, hash64, read_claim_detail, require, require_gate_c_status
from protected_historical_clock import HEARTBEAT_INTERVAL_MS, ProtectedHistoricalClock, checkpoint_db_preset
from protected_private_registration_run import (
    acknowledge_requested_slot, receipt_checkpoint, receipt_payout, receipt_settlement_anchor, receipt_settlement_view,
    requested_heartbeat_slot, settlement_at_acceptance, wait_until,
)
from protected_registration_workflow import chain_identity, write_new
from rfc12_acceptance_observe import sha256_file


def read(path):
    return json.loads(path.read_bytes())


def connect(port, timeout=6, *, paid=False):
    try:
        client = PaidPeerRpc if paid else WsRpc
        return client('127.0.0.1', port, timeout=timeout)
    except OSError:
        return None


def agreed(clients, expected):
    views = [chain_identity(c, expected)[0] for c in clients]
    return views[0] if all(v['sink'] == views[0]['sink'] for v in views) else None


def heartbeat(clock, clients, expected, before, *, on_disagreement=None, transaction_id=None, max_slot_gap_ms=HEARTBEAT_INTERVAL_MS, wait_deadline=None):
    permit = clock.directory / 'heartbeat-permit.json'
    with tempfile.NamedTemporaryFile(mode='w', dir=clock.directory, delete=False) as stream:
        json.dump(dict(sink=before['sink'], daa=before['virtualDaaScore'], transactionId=transaction_id), stream)
    os.replace(stream.name, permit)

    next_retry = 0

    def changed():
        nonlocal next_retry
        clock._alive()
        views = [chain_identity(c, expected)[0] for c in clients]
        common = all(v['sink'] == views[0]['sink'] for v in views)
        if common and views[0]['sink'] != before['sink']:
            return views[0]
        if on_disagreement and (not common or any(v['tipHashes'] != [v['sink']] for v in views)):
            if time.monotonic() >= next_retry:
                on_disagreement(views)
                next_retry = time.monotonic() + 2
        acknowledge_requested_slot(clock, before, max_slot_gap_ms)
        return None

    with requested_heartbeat_slot(clock, before):
        clock.advance_to(clock.current + HEARTBEAT_INTERVAL_MS)
        return wait_until(wait_deadline if wait_deadline is not None else time.monotonic() + 60, changed)


def pending_payment(client, sink, receipt, saved):
    dag = client.call('getBlockDagInfo')
    require(dag['sink'] == sink, 'pending reward peer moved')
    payout = receipt_payout(client, receipt, dag=dag)
    require(payout is not None and payout == saved, 'pending worker output differs from the saved payout')
    accepted = payout['output']['blockDaaScore']
    row = settlement_at_acceptance(client, accepted)
    require(row['available'] is True and row['settled'] is False and row.get('dnsRetiredAt') is None
            and row['sinkDaa'] == block_read(client, sink)['header']['daaScore']
            and row.get('securityCertificationPremise') and 0 <= row['safeFrontierDaa'] < accepted,
            'expected a pending reward under the selected Gate C frontier')
    return dict(sink=sink, payout=payout, settlement=row)


def accounting(clients, expected, sink, claim, receipt, payouts, quantum, *, pending=False):
    stamps = [chain_identity(c, expected)[1] for c in clients]
    require(all(stamp[0] == sink for stamp in stamps), 'accounting peer is off the expected branch')
    roots, spends = [], []
    for c in clients:
        vesting = c.call('getPalwRewardVesting', dict(bond='', payoutAddress='', claimId=claim or '',
                        limit=1, after='', execAfter=''))
        require(vesting['available'], 'PALW root unavailable')
        roots.append(hash64(vesting['stateRoot']))
        if claim:
            detail = json.loads(read_claim_detail(c, claim)['viewJson'])
            indices = detail['receiptQuanta']['spentIndices']
            require(detail['tipBlock'] == sink and detail['claim']['claimId'] == claim and require_gate_c_status(detail),
                    'selected receipt claim or Gate C certification changed')
            require(detail['claim']['phase'] == 'final' and detail['receiptQuanta']['spentIndicesComplete']
                    and indices.count(quantum) == 1 and len(set(indices)) == len(indices), 'selected receipt spend changed')
            spends.append(indices)
    require(len(set(roots)) == 1 and (not spends or spends[1:] == spends[:-1]), 'peer accounting differs')
    if pending:
        settlement = [pending_payment(c, sink, receipt, payouts[i]) for i, c in enumerate(clients)]
        require(all(row == settlement[0] for row in settlement), 'peers disagree on the pending worker reward')
    else:
        settlement = receipt_settlement_view(clients, expected, receipt, seen_payouts=payouts) if claim else None
    if claim:
        require(settlement is not None, 'worker outpoint or native settlement unavailable')
        require(all(row['payout']['utxoObservation'] == 'unspent-at-read' for row in settlement),
                'controlled reorg lost the previously unspent worker output')
    require(all(chain_identity(c, expected)[1] == stamp for c, stamp in zip(clients, stamps)),
            'branch generation moved during accounting')
    return dict(sink=sink, roots=roots, spentIndices=spends, settlement=settlement)


def run(home, snapshot, output, base, registered, validator, *, pending=False, award_audit=None):
    with volume_writer(output, S3_FREE_FLOOR):
        return run_branches(home, snapshot, output, base, registered, validator, pending=pending, award_audit=award_audit)


def run_branches(home, snapshot, output, base, registered, validator, *, pending, award_audit):
    require(re.fullmatch('[0-9a-f]{32}', snapshot), 'invalid snapshot identifier')
    image = home.parent / ('.' + home.name + '.snapshots') / snapshot
    manifest, source = read(image / 'manifest.json'), image / 'data'
    require(manifest['home'] == str(home) and inventory(source, home) == manifest['files'], 'snapshot inventory differs')
    require(output.is_absolute() and not output.exists() and not output.is_relative_to(home)
            and not output.is_relative_to(image.parent), 'use a fresh output outside the home and snapshots')
    cfg = read(source / 'run.json')
    run_dir = latest(source)
    clock_state = read(run_dir / 'clock/clock.json')
    boot = read(source / Path(cfg['registration']['bootstrap']).relative_to(home))
    expected = dict(genesisHash=boot['profile']['genesis'], consensusParamsId=boot['profile']['consensusParamsId'])
    require(clock_state['genesis'] == expected['genesisHash'] == manifest['identity']['genesis']
            and manifest['identity']['profile'] == 'tfo3' and not boot['profile']['skipProofOfWork'], 'expected native TFO3 snapshot')
    build = read(run_dir / 'node-build.json') if (run_dir / 'node-build.json').exists() else None
    binary = Path(build['path'] if build else cfg['node'])
    env = read(source / 'environment.json')
    digest = build['sha256'] if build else env['binarySha256']['misaka-rfc12-private-node']
    require(binary.is_file() and sha256_file(binary) == digest, 'snapshot executable differs')
    policy = source / Path(boot['policyFile']).relative_to(home)
    require(registered or validator and validator.is_file(), 'award reorg requires --consumed-validator')
    claim = receipt = payouts = quantum = None
    if registered:
        require(manifest.get('registration') and not (run_dir / 'studio/original.json').exists(), 'expected registered pre-inference snapshot')
    else:
        if pending:
            result = receipt_checkpoint(run_dir)
        else:
            result = read(run_dir / 'result.json')
            require(result['status'] == 'receipt-settled', 'reorg requires a settled live award')
        claim, receipt, quantum = (result['receiptAudit'][k] for k in ('claim', 'block', 'quantumIndex'))
        payouts = read(run_dir / 'studio/receipt-payout.json')
    db_run = run_dir
    while (db_run / 'warmup-resume.json').exists():
        db_run = source / Path(read(db_run / 'warmup-resume.json')['source']).relative_to(home)
    output.mkdir(mode=0o700)
    alternatives = []
    outcome = dict(snapshot=snapshot, expected=expected, claim=claim, receipt=receipt)
    presets = [checkpoint_db_preset(run_dir, i) for i in range(len(cfg['peers']))]
    outcome['rocksdbPresets'] = presets
    if pending:
        outcome['mode'] = 'pending-award'
        require(len(payouts) == 3, 'expected three saved worker payouts')
    for branch, count, length, address in [('alternate', 2, 6, boot['workers']['payout']['address']),
                                            ('original', 3, 2, boot['workers']['heartbeat']['address'])]:
        work = output / branch
        work.mkdir(mode=0o700)
        topology = peers(base)[:count]
        require(not {p[k] for p in topology for k in ('p2p','grpc','borsh','json')} &
                {p[k] for p in cfg['peers'] for k in ('p2p','grpc','borsh','json')}, 'fork ports overlap the source')
        # Cold journal replay must finish after peer shutdown and before removing the fork DBs.
        with tempfile.TemporaryDirectory(dir=work) as scratch:
            database_root = Path(scratch)
            with ExitStack() as stack:
                clock = stack.enter_context(ProtectedHistoricalClock(work / 'clock', expected['genesisHash'],
                                            boot['genesisTimestampMs'], clock_state['timestampMs']))
                for i, ports in enumerate(topology):
                    appdir = database_root / f'peer-{i}'
                    copy_stopped_tree(db_run / f'peer-{i}', appdir, min_free_bytes=S3_FREE_FLOOR)
                    args = ['--private-probe-salt=' + cfg['registration']['salt'], '--private-probe-protected-policy=' + str(policy),
                            '--testnet', '--netsuffix=12', '--nodnsseed', '--outpeers=0', '--disable-upnp', '--unsaferpc', '--utxoindex',
                            '--appdir=' + str(appdir), f"--listen=127.0.0.1:{ports['p2p']}", f"--rpclisten=127.0.0.1:{ports['grpc']}",
                            f"--rpclisten-borsh=127.0.0.1:{ports['borsh']}", f"--rpclisten-json=127.0.0.1:{ports['json']}"]
                    if presets[i]:
                        args.append('--rocksdb-preset=' + presets[i])
                    if i == 0:
                        args.append('--palw-heartbeat-miner-address=' + address)
                    clock.start_peer(f'peer-{i}', binary, args, heartbeat_permit=clock.directory / 'heartbeat-permit.json' if i == 0 else None)
                clock.seal(timeout=60)
                clients = [stack.enter_context(closing(wait_until(time.monotonic()+600, lambda p=p: connect(p['json'])))) for p in topology]
                for c in clients:
                    c.sock.settimeout(cfg['stepTimeoutSeconds'])
                for c in clients[1:]:
                    c.call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=base), isPermanent=True))
                wait_until(time.monotonic()+60, lambda: True if all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients) else None)
                view = wait_until(time.monotonic()+60, lambda: agreed(clients, expected))
                if branch == 'alternate':
                    outcome['commonParent'] = view['sink']
                require(view['sink'] == outcome['commonParent'], 'branches did not start from the same selected block')
                for _ in range(length):
                    child = heartbeat(clock, clients, expected, view)
                    block = block_read(clients[0], child['sink'], transactions=True)
                    require(block['verboseData']['selectedParentHash'] == view['sink'] and block['header']['powAlgoId'] == 8,
                            'unexpected branch extension')
                    view = child
                    if branch == 'alternate':
                        alternatives.append(block)
                outcome[branch] = dict(tip=view['sink'], daa=view['virtualDaaScore'])
                if branch == 'original':
                    outcome['before'] = accounting(clients, expected, view['sink'], claim, receipt, payouts, quantum, pending=pending)
                    # Bring both owned historical clocks to the same time before delivering
                    # the separately validated branch. The heartbeat permit still pins its old parent.
                    while clock.current < outcome['alternate']['clockMs']:
                        clock.advance_to(min(outcome['alternate']['clockMs'], clock.current + HEARTBEAT_INTERVAL_MS))
                    outcome['alternateSubmissions'] = []
                    for block in alternatives:
                        response = clients[0].call('submitBlock', dict(block=block, allowNonDAABlocks=False))
                        require(response['report']['type'] == 'success', f'alternate heartbeat rejected: {response}')
                        outcome['alternateSubmissions'].append(dict(block=block['header']['hash'], report=response['report']))
                    def switched():
                        state = agreed(clients, expected)
                        return state if state and state['sink'] == outcome['alternate']['tip'] else None
                    wait_until(time.monotonic()+90, switched)
                    changes = [c.call('getVirtualChainFromBlock', dict(startHash=view['sink'], includeAcceptedTransactionIds=False,
                                 minConfirmationCount=None)) for c in clients]
                    require(all(view['sink'] in x['removedChainBlockHashes'] and outcome['alternate']['tip'] in x['addedChainBlockHashes']
                                for x in changes), 'native branch removal/addition missing')
                    outcome['changes'] = changes
                    outcome['after'] = accounting(clients, expected, outcome['alternate']['tip'], claim, receipt, payouts, quantum, pending=pending)
                    direct = outcome['alternate']['accounting']
                    require(outcome['after']['roots'][0] == direct['roots'][0], 'reorg root differs from direct branch application')
                    if claim:
                        after_payment, direct_payment = outcome['after']['settlement'][0], direct['settlement'][0]
                        accepted = direct_payment['payout']['output']['blockDaaScore']
                        require(outcome['after']['spentIndices'][0] == direct['spentIndices'][0]
                                and after_payment['payout'] == direct_payment['payout']
                                and (after_payment['settlement'] == direct_payment['settlement'] if pending else
                                     receipt_settlement_anchor(after_payment['settlement'], accepted)
                                     == receipt_settlement_anchor(direct_payment['settlement'], accepted)),
                                'reorg reward differs from direct branch application')
                        outcome['repeatedSpend'] = check_consumed(clients, cfg, policy, expected, claim, receipt, payouts[0], work, validator, award_audit=award_audit)
                        settled = outcome['after']['settlement'][0]['settlement']
                        if settled['settled'] and settled.get('dnsRetiredAt') is None and settled.get('securityCertificationPremise'):
                            anchor = outcome['repeatedSpend']['audit']['frontierAttempt']
                            require(anchor and anchor['claim'] != claim and anchor['certifiedDaa'] is not None
                                    and anchor['acceptedDaa'] == settled['safeFrontierDaa']
                                    and anchor['blueScore'] == settled['safeFrontierBlueScore']
                                    and anchor['acceptedDaa'] >= payouts[0]['output']['blockDaaScore']
                                    and anchor['acceptedDaa'] <= anchor['finalDaa'] <= anchor['certifiedDaa'],
                                    'paid UTXO lacks a covering certified attempt in the audited selected state')
                    require(outcome['before']['spentIndices'] == outcome['after']['spentIndices'], 'spend changed on common receipt prefix')
                else:
                    outcome[branch]['clockMs'] = clock.current
                    outcome[branch]['accounting'] = accounting(clients, expected, view['sink'], claim, receipt, payouts, quantum, pending=pending)
            if claim and branch == 'original':
                spent = outcome['repeatedSpend']
                journals = []
                for i in range(len(topology)):
                    databases = list((database_root / f'peer-{i}').glob('*/datadir/consensus/consensus-*/CURRENT'))
                    require(len(databases) == 1, f'expected one cold consensus database on peer {i}')
                    replay = subprocess.run([str(validator), '--cold-journal', str(databases[0].parent),
                                             str(policy), cfg['registration']['salt'], str(work / 'award-applied.borsh')],
                                            capture_output=True, timeout=120)
                    (work / f'award-journal-peer-{i}.stderr').write_bytes(replay.stderr)
                    require(replay.returncode == 0, f'peer {i} award journal validation exited {replay.returncode}')
                    row = json.loads(replay.stdout)
                    require(row['powAlgoId'] == 7 and row['block'] == receipt and row['fullStateRestored']
                            and row['parent'] == spent['awardParent']['parent']
                            and row['revertedRoot'] == spent['awardParent']['root']
                            and row['appliedRoot'] == spent['awardApplied']['root'], 'journal differs from signed award accounting')
                    journals.append(dict(peer=i, exitCode=replay.returncode, **row))
                outcome['awardJournalReplay'] = journals
        write_new(work / 'outcome.json', outcome[branch])
    write_new(output / 'result.json', outcome)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--home', required=True, type=Path)
    parser.add_argument('--snapshot', required=True)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--port-base', required=True, type=int)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--registered-preflight', action='store_true')
    mode.add_argument('--pending-award', action='store_true', help='verify an audited, paid award whose Gate C frontier still precedes acceptance')
    parser.add_argument('--consumed-validator', type=Path)
    parser.add_argument('--award-audit', type=Path, help='reuse the signed award parent and applied carriages from check_consumed')
    args = parser.parse_args()
    run(args.home.resolve(), args.snapshot, args.output.resolve(), args.port_base, args.registered_preflight, args.consumed_validator, pending=args.pending_award, award_audit=args.award_audit)
