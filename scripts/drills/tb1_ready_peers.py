"""Check funded EXEC and PANEL Ready carriers on four real loopback TB1 nodes."""
from paid_profiles import PAID_FAST, PAID_PROFILES, paid_profile
import argparse
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time

from palw_devnet_reorg import agreed, connect, heartbeat
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, chain_read, require
from protected_historical_clock import HEARTBEAT_INTERVAL_MS, ProtectedHistoricalClock
from protected_registration_workflow import chain_identity
from protected_inventory_acceptance import observe_transaction
from protected_private_registration_run import retry_retained_sink, retry_shared_child, wait_until


def paid_turn_parent(paid, clients, expected, synchronize):
    deadline = min(paid.deadline, time.monotonic() + 600)
    while time.monotonic() < deadline:
        paid.check()
        views = [chain_identity(client, expected)[0] for client in clients]
        if all(view['sink'] == views[0]['sink'] for view in views):
            return views[0]
        synchronize(views)
        time.sleep(2)
    raise TimeoutError('paid peers did not agree on the next turn parent')


def quorum_support(rows, dirs, rounds, end_cut, prefix=0):
    # Read the signed wire fields again from the bytes matched in each accepted
    # block. The chosen fee inputs alone do not establish common VSS ends.
    support = {}
    for row in rows.values():
        packet = (dirs[row['slot']] / 'outbox' / row['outbox']).read_bytes()
        require(packet[:12] == b'TB1RDY01' + (64).to_bytes(4, 'big'), 'wrong Ready envelope')
        round_id = packet[12:76].hex()
        dealer = int.from_bytes(packet[76:80], 'big')
        holder = int.from_bytes(packet[80:84], 'big')
        transcript = packet[84:148].hex()
        require(packet[148:212].hex() == end_cut and holder == row['slot'], 'Ready cites a different end or holder')
        require(round_id in rounds and dealer < 3 and prefix + 6 < row['blueScore'] <= prefix + 13, 'Ready outside the planned set or window')
        record = support.setdefault((round_id, dealer), dict(transcript=transcript, holders=[]))
        require(record['transcript'] == transcript and holder not in record['holders'], 'conflicting or duplicate support')
        record['holders'].append(holder)
    groups = []
    for round_id in rounds:
        for dealer in range(3):
            record = support.get((round_id, dealer))
            require(record and len(record['holders']) == 3, 'insufficient distinct holders')
            groups.append(dict(round=round_id, dealer=dealer, transcript=record['transcript'], holders=sorted(record['holders'])))
    return groups


def run(binary, generator, work, metal, profile, quorum=False, resume=None, producer=False, maturity_schedule=False, require_claim=False, producer_prefix=None, panels=False, paid_job=None, before_original=False):
    # Serialize the entire paid run, including genesis generation and opening all
    # three DBs, with snapshot, build and maintenance writers on this volume.
    if isinstance(paid_job, Path):
        from palw_devnet_volume import volume_writer
        from paid_qf1_bootstrap import PaidBootstrap
        paid = PaidBootstrap(paid_job, work)
        require(profile == paid_profile(paid.job) and quorum, 'paid job and selected private quorum profile must agree')
        with volume_writer(work, paid.floor, paid.growth):
            with paid.monitor_volume():
                if resume is not None:
                    from paid_mature_checkpoint import open_checkpoint
                    if before_original:
                        from paid_mature_checkpoint import open_before_original
                        paid.checkpoint = open_before_original(paid, resume, generator)
                    else:
                        paid.checkpoint = open_checkpoint(paid, resume)
                    paid.data_root = Path(paid.checkpoint.get('dataRoot',str(resume)))
                    paid.evidence_root = resume
                paid.plan_run(generator)
                compare_reader = None
                if paid.job.get('launch_award'):
                    compare_reader = Path(paid.job['stopped_reader']).resolve(strict=True)
                result = run(binary, generator, work, metal, profile, quorum, resume, producer, maturity_schedule,
                             require_claim, producer_prefix, panels, paid)
                if compare_reader is not None and 'matureState' not in result:
                    from paid_live_launch import stopped_handoff
                    stopped_handoff(paid, result, compare_reader)
            if 'matureState' in result:
                from paid_mature_checkpoint import seal
                seal(paid, result)
                return dict(testKind='retained-native-maturity-input', tip=result['matureState']['tip'],
                            checkpoint=str(work/'paid-mature-checkpoint.json'), nodeExitCodes=result['exitCodes'])
            return result
    paid = paid_job
    if paid:
        require(profile in PAID_PROFILES and quorum and not any((producer, panels, maturity_schedule)),
                'paid preparation requires a fresh isolated paid quorum')
    require((profile in PAID_PROFILES) == bool(paid), 'paid profile requires --paid-job')
    node_count = 3 if paid else 4
    holder_nodes = [0, 1, 2, 0] if paid else list(range(4))
    if panels:
        require(require_claim, 'independent panels require a producer claim fixture')
    if producer_prefix:
        require(require_claim, 'a producer replay prefix requires claim verification')
    if require_claim:
        require(producer, "claim verification requires a restored producer fixture")
    if maturity_schedule:
        require(not resume and quorum and profile == 'tb1-short-v1', 'maturity schedule requires fresh short-profile quorum')
    if not paid:
        work.mkdir(mode=0o700)
    config = (paid.data_root if paid else (resume or work)) / 'config'
    data_root = paid.data_root if paid else work
    if paid and paid.checkpoint:
        cut = paid.checkpoint
        meta, initial_ms = cut['meta'], cut['clockMs']
        saved = {'terminalSink':cut['initialTip']}
        reopened = json.loads(subprocess.check_output([generator, '--describe', config, profile], timeout=45))
        require(reopened == paid.plan and all(meta.get(k) == v for k,v in reopened.items()), 'reopened genesis or role schedule changed')
    elif resume:
        from tb1_exec_window import restore
        require(quorum and profile == 'tb1-short-v1', 'window audit requires short quorum fixture')
        meta = json.loads(subprocess.check_output([generator, '--describe', config, profile], timeout=45))
        saved, initial_ms, verifier_cut = restore(resume, work, meta, generator)
    else:
        modes = ['--maturity-quorum' if maturity_schedule else '--quorum'] if quorum else []
        meta = json.loads(subprocess.check_output([generator, config, profile, *modes], timeout=45))
        if paid:
            require(all(meta[k] == v for k, v in paid.plan.items()), 'generated genesis differs from paid maturity plan')
        initial_ms = meta['genesisMs']
    ordinary = None
    if paid and paid.job.get('ordinary_8k_artifact'):
        from paid_ordinary_work import OrdinaryWork
        ordinary = OrdinaryWork(paid, meta['paid']['floorSeats'])
    if producer:
        close = saved['execClose']
        seats = {}
        for peer, index in [(3, 4)] + ([(0, 5), (1, 6), (2, 7)] if panels else []):
            seed = work / f'seat-{index}.seed'
            seat = json.loads(subprocess.check_output([
                generator, '--prepare-producer', config, profile, resume / 'close.borsh',
                close['receipt']['block'], close['state']['root'], str(index), seed,
            ], timeout=45))
            require(seat['committedRoot'] == close['receipt']['committedRoot'] and seat['freeze'] == close['receipt']['freeze']
                    and seat['fee'] not in close['reservedPublicationInputs'], 'seat conflicts with saved close')
            seats[peer] = seat, seed
        for field in ('publicKey', 'bond', 'fee'):
            require(len({seat[field] for seat, _ in seats.values()}) == len(seats), 'duplicate ' + field)
    expected = dict(genesisHash=meta['genesis'], consensusParamsId=meta['consensusParamsId'])
    node_args = ['--private-probe-salt=' + '1f' * 32, '--private-probe-tb1-dir=' + str(config),
                 '--testnet', '--netsuffix=12', '--nodnsseed', '--outpeers=0', '--disable-upnp', '--unsaferpc',
                 '--nologfiles', '--ram-scale=0.15', '--palw-host-memory-budget=10737418240', f'--palw-host-node-count={node_count}']
    prefix = meta['paid']['prefix'] if paid else 0
    if paid:
        node_args.append(f"--storage-cap-bytes={paid.job['node_cap_bytes']}")
    if quorum:
        require(meta['registrationFromDaa'] == 1, 'quorum fixture requires tb1-short-v1 with registration at DAA 1')
    dirs = [config / f'holder-{i}' for i in range(4)]
    with ExitStack() as stack:
        clock = stack.enter_context(ProtectedHistoricalClock(work / 'clock', meta['genesis'], meta['genesisMs'],
                                                            initial_ms, profile=profile))
        nonce_dir = work / "nonce" if metal else None
        if nonce_dir:
            nonce_dir.mkdir(mode=0o700)
        sockets = [stack.enter_context(closing(socket.socket())) for _ in range(16)]
        previous = json.loads((dirs[0] / 'vss-peers.json').read_bytes()) if resume else []
        for i, sock in enumerate(sockets):
            port = int(previous[i].split(':')[1]) if resume and i < 4 else 0
            sock.bind(('127.0.0.1', port))
        ports = [s.getsockname()[1] for s in sockets]
        addresses = [f'127.0.0.1:{port}' for port in ports[:4]]
        clients = []
        restart_args = []
        for i, directory in enumerate(dirs):
            peers = directory / 'vss-peers.json'
            if resume:
                require(json.loads(peers.read_bytes()) == addresses, 'saved VSS routes differ')
            else:
                peers.write_text(json.dumps(addresses))
        if paid:
            sockets[3].close()
        for i, directory in enumerate(dirs[:node_count]):
            for sock in sockets[i::4]:
                sock.close()
            args = [*node_args, '--appdir=' + str(data_root / f'db-{i}'), '--palw-tb1-holder-dir=' + str(directory),
                    f'--listen=127.0.0.1:{ports[i+4]}', f'--rpclisten=127.0.0.1:{ports[i+8]}',
                    f'--rpclisten-json=127.0.0.1:{ports[i+12]}']
            if paid:
                if i and profile == PAID_FAST and paid.job.get('launch_award'):
                    # Each pruned peer funds normal BASE0 claims with its own seat.
                    # Only the archive keeps the two bounded evidentiary originals.
                    args.extend(['--palw-canonical-claims', '--palw-canonical-interval-daa=8'])
                if i and paid.job.get('launch_award'):
                    args.append('--loglevel=info,kaspa_consensus::pipeline::virtual_processor::processor::palw_pruning_capture_v1=debug')
                seats = meta['paid']['floorSeats']
                require(len(seats) == len({s['bond'] for s in seats}) == len({s['key'] for s in seats})
                        == len({s['fee'] for s in seats}) == 8, 'expected eight different funded bonds and keys')
                seat = seats[5+i]
                if ordinary:
                    args.append('--palw-class-artifact=' + str(ordinary.path))
                    if i == 1:
                        from paid_ordinary_work import CLASS
                        args.append('--palw-producer-class=' + CLASS)
                args.extend(['--palw-produce' if i == 0 or (ordinary and i == 1) else '--palw-panel', '--utxoindex', '--enable-unsynced-mining',
                             '--palw-producer-key=' + seat['key'], '--palw-producer-bond=' + seat['bond'],
                             '--palw-fee-outpoint=' + seat['fee'], '--palw-producer-pay-address=' + seat['address']])
                for extra in seats[i:5:node_count]:
                    args.append('--palw-drill-extra-seat=key={key},bond={bond},fee={fee},pay={address}'.format(**extra))
            if paid and i == 0:
                if paid.job.get('launch_award'):
                    capture_dir = data_root / 'paid-freeprompt'
                    capture_dir.mkdir(mode=0o700, exist_ok=True)
                    args.extend(['--palw-canonical-claims', '--palw-canonical-interval-daa=8',
                                 '--palw-canonical-capture-dir=' + str(capture_dir)])
                    args.append('--archival')
                args.append('--private-probe-extra-tb1-holder=' + str(dirs[3]))
            if producer and i in seats:
                seat, seed = seats[i]
                args.extend(['--palw-produce' if i == 3 else '--palw-panel', '--utxoindex', '--enable-unsynced-mining', '--palw-producer-key=' + str(seed),
                             '--palw-producer-bond=' + seat['bond'], '--palw-fee-outpoint=' + seat['fee'],
                             '--palw-producer-pay-address=' + seat['address']])
            restart_args.append(args.copy())
            permit = clock.directory / 'heartbeat-permit.json' if i == 0 else None
            if permit:
                args.append('--palw-heartbeat-miner-address=' + meta['pay'])
            clock.start_peer(f'peer-{i}', binary, args, heartbeat_permit=permit, heartbeat_nonce_dir=nonce_dir if permit else None,
                             floor_parent=(clock.directory / 'floor-parent' if paid and i == 0 else
                                           clock.directory / 'ordinary-8k-parent' if ordinary and i == 1 else None))
        clock.seal(timeout=60)
        startup_deadline = time.monotonic() + 150
        for port in ports[12:12+node_count]:
            def ready():
                clock._alive()
                return connect(port, timeout=60 if paid else 6, paid=bool(paid))
            clients.append(stack.enter_context(closing(wait_until(startup_deadline, ready))))
        for client in clients[1:]:
            client.call('addPeer', dict(peerAddress=dict(ip='127.0.0.1', port=ports[4]), isPermanent=True))
        wait_until(time.monotonic()+30, lambda: all(c.call('getConnectedPeerInfo')['peerInfo'] for c in clients) or None)
        if not resume:
            wait_until(time.monotonic()+45, lambda: all(f'slot {i} completed 60 authenticated VSS transfers'
                        in (clock.directory / f'peer-{holder_nodes[i]}.log').read_text() for i in range(4)) or None)
        manifests = [json.loads((data_root / f'db-{i}/rfc12-private-probe-v1.json').read_bytes()) for i in range(node_count)]
        require(all(m == manifests[0] and m['genesis'] == meta['genesis'] and m['skipProofOfWork'] is False
                    and m['consensusParamsId'] == meta['consensusParamsId'] for m in manifests), 'private policy mismatch')
        require((manifests[0]['retirement'] is not None) == (profile != 'tb1-v1'), 'unexpected settlement policy')
        before = agreed(clients, expected)
        if producer:
            require(all(pinned_carriage(c, saved['terminalSink']) == saved['execClose']['state'] for c in clients),
                    'producer peers disagree on saved close')
        else:
            if paid and paid.checkpoint and paid.checkpoint['state'].get('stage') == 'before-original':
                anchor = saved['terminalSink']
                require(before, 'reopened peers disagree on selected tip')
                if before['sink'] != anchor:
                    for c in clients:
                        chain_read(c, anchor, paid.checkpoint['bootstrap']['maxTotalBlue'], tip=before['sink'],
                                   include_transactions=False)
                # A signed publication belongs to the selected ancestry where it
                # was prepared. A divergent branch must never re-offer that packet.
                anchors = {json.loads(Path(path).read_text())['tip']
                           for path in paid.checkpoint['state'].get('stageJournals', {}).values()}
                for stage_anchor in anchors - {anchor, before['sink']}:
                    for c in clients:
                        chain_read(c, stage_anchor, paid.checkpoint['bootstrap']['maxTotalBlue'], tip=before['sink'],
                                   include_transactions=False)
                paid.checkpoint['state']['tip'] = before['sink']
                paid.checkpoint['initialTip'] = before['sink']
            else:
                require(before and before['sink'] == (saved['terminalSink'] if resume else meta['genesis']), 'wrong starting sink')
            if paid and paid.checkpoint:
                start_blue = block_read(clients[0], before['sink'])['header']['blueScore']
                paid.set_resume_budget(start_blue)
        if paid and paid.checkpoint and paid.job.get('launch_award'):
            from paid_live_launch import recover_paid_captures
            require(before, 'reopened peers disagree before canonical carrier recovery')
            recover_paid_captures(paid, clients[0])
        for split in ([] if paid and paid.checkpoint else meta.get('splits', []) + ([meta['paid']['split']] if paid else [])):
            reply = clients[0].call('submitTransaction', dict(transaction=split['transaction'], allowOrphan=False))
            require(reply['transactionId'] == split['id'], 'unexpected fee split transaction ID')
        if metal:
            worker = Path(__file__).with_name('tfo3-heartbeat-metal') / 'worker.py'
            gpu_log = stack.enter_context((work / 'nonce-worker.log').open('w'))
            # At workLog2=24, 2^32 hashes buys about 256 average heartbeats.
            # Budget for the remaining paid run, including variance, within the worker's limit.
            hash_limit = 1 << 32
            if paid:
                remaining_blocks = paid.max_total_blue - block_read(clients[0], before['sink'])['header']['blueScore']
                hash_limit = min(1 << 62, max(hash_limit, remaining_blocks * (2 << 24)))
            gpu = stack.enter_context(subprocess.Popen([sys.executable, worker, '--dir', nonce_dir, '--seconds', str(paid.job['timeout']) if paid else ('230' if resume else '150'),
                                     '--hash-limit', str(hash_limit)], stdout=gpu_log, stderr=gpu_log))
            stack.callback(gpu.terminate)
        # H2 may withhold a second heartbeat in the same DAA relay slot.
        # Reoffer only a retained direct child through the ordinary RPC validator.
        retried = set()
        def synchronize(views):
            retried.update(v['sink'] for v in views if any(v['sink'] != peer['sink'] for peer in views)
                           and (not before or v['sink'] != before['sink']))
            try:
                if not retry_shared_child(clients, views):
                    retry_retained_sink(clients, views, relay_missing=True)
            except socket.timeout:
                if not paid:
                    raise
                # A retained block may already have landed. The heartbeat loop
                # reads fresh selections before deciding whether to relay again.
                paid.check()
                print('Retained block relay timed out; polling peer agreement', file=sys.stderr, flush=True)
        def step(view, transaction_id=None):
            if metal and gpu.poll() is not None:
                raise RuntimeError(f'heartbeat nonce worker exited with status {gpu.returncode}; see {work / "nonce-worker.log"}')
            if paid:
                paid.check_head(clients, view)
            gap = max(HEARTBEAT_INTERVAL_MS, ordinary.seconds * 1000) if ordinary else HEARTBEAT_INTERVAL_MS
            return heartbeat(clock, clients, expected, view, on_disagreement=synchronize, transaction_id=transaction_id,
                             max_slot_gap_ms=gap, wait_deadline=min(paid.deadline, time.monotonic() + 600) if paid else None)
        def finish_paid(prepared_child=None):
            def advance(txid):
                view = paid_turn_parent(paid, clients, expected, synchronize)
                paid.check_head(clients, view)
                if txid is None:
                    if ordinary:
                        moved = ordinary.turn(clock, clients, expected, view, step)
                        if moved:
                            return moved
                    moved = paid.floor_turn(clock, clients, expected, view)
                    if moved:
                        return moved
                return step(view, txid)
            if paid.checkpoint:
                final_receipt = paid.resume(generator, config, ports[12:15], advance)
            else:
                if 'legacy_market_seed_cap_sompi' in paid.job:
                    from paid_legacy_market import preflight
                    from paid_moe3_source import publish
                    parent, market = preflight(paid, clients, generator, config)
                    publish(work / 'legacy-market-before-maturity.json',
                            dict(genesis=meta['genesis'], observedAt=parent, state=market,
                                 seedCapSompi=paid.job['legacy_market_seed_cap_sompi'], feeCapSompi=paid.job['fee_cap']))
                final_receipt = paid.execute(generator, config, meta, ports[12:15], prepared_child, advance)
            if 'matureState' in final_receipt:
                require(agreed(clients,expected)['sink'] == final_receipt['matureState']['tip'], 'mature cut moved before stopping')
                clock.close()
                exits = [peer['child'].returncode for peer in clock.peers.values()]
                require(exits == [0]*3, 'mature checkpoint needs three clean node exits')
                return dict(**final_receipt, clockMs=clock.current, exitCodes=exits)
            if paid.job.get('launch_award'):
                from paid_live_launch import finish
                final_receipt['launch'] = finish(paid, clients, generator, config, clock.directory, ports[12:15],
                                                 expected, advance, final_receipt['result'])
            return final_receipt
        if paid and paid.checkpoint:
            return finish_paid()
        if producer:
            from tb1_exec_window import observe_producer, replay_producer_prefix
            if producer_prefix:
                replay_producer_prefix(clock, clients, producer_prefix, saved, expected)
            return observe_producer(clock, clients, seats[3][0], saved, expected, step, require_claim,
                                    [seats[i][0] for i in range(3)] if panels else [])
        if resume:
            from tb1_exec_window import audit
            return audit(clock, clients, dirs, meta, saved, before, step, verifier_cut)
        if paid:
            before = paid.register(clients, expected, config, generator, meta, before, step)
        selected = []
        for _ in range(6):
            before = step(before)
            header = block_read(clients[0], before['sink'])['header']
            require(header['blueScore'] == prefix+len(selected)+1 and header['powAlgoId'] == 8, 'unexpected selected heartbeat')
            selected.append(before['sink'])
        split_acceptance = {}
        for split in meta.get('splits', []):
            evidence = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=meta['genesis'],
                                                    transactionId=split['id']), maximum_chain_blocks=prefix+6)
                        for c in clients]
            require(len({e['acceptingBlock'] for e in evidence}) == 1, 'peers disagree on fee split acceptance')
            split_acceptance[split['id']] = evidence[0]['acceptingBlock']
        def packets():
            result = {}
            for i, directory in enumerate(dirs):
                files = list((directory / 'outbox').glob('*.tb1ready'))
                if len(files) != 8:
                    return None
                for path in files:
                    packet = path.read_bytes()
                    result[packet.hex()] = (i, path.name)
            require(len(result) == 32, 'duplicate or missing Ready')
            return result
        published = wait_until(time.monotonic()+30, packets)

        def funded():
            rows = {}
            # A quiet relay queue may flush on the next block. First check
            # that each holder's ordinary local mempool admitted its own row.
            for i, node in enumerate(holder_nodes):
                client = clients[node]
                entries = client.call('getMempoolEntries', dict(includeOrphanPool=False, filterTransactionPool=False))['mempoolEntries']
                local = [e for e in entries if published.get(e['transaction']['payload'], (None,))[0] == i]
                points = json.loads((dirs[i] / 'ready-fees.json').read_text())['outpoints']
                expected_inputs = {f"{meta['rounds'][r]}-{i}-{dealer}.tb1ready": point
                                   for r, group in enumerate(points) for dealer, point in enumerate(group) if point}
                names = set()
                for entry in local:
                    tx = entry['transaction']
                    _, name = published[tx['payload']]
                    require(len(tx['inputs']) == len(tx['outputs']) == 1 and 0 < entry['fee'] <= 1_000_000,
                            'unexpected Ready fee or change')
                    prev = tx['inputs'][0]['previousOutpoint']
                    require(name not in names and expected_inputs.get(name) == f"{prev['transactionId']}:{prev['index']}",
                            'duplicate Ready or foreign fee input')
                    names.add(name)
                    rows[tx['verboseData']['transactionId']] = dict(slot=i, outbox=name, fee=entry['fee'],
                        payloadSha256=hashlib.sha256(bytes.fromhex(tx['payload'])).hexdigest())
                if names != expected_inputs.keys():
                    return None
            require(len(rows) == (18 if quorum else 4), 'wrong funded Ready count')
            return rows

        try:
            rows = wait_until(time.monotonic()+30, funded)
        except TimeoutError:
            for i, client in enumerate(clients):
                entries = client.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
                print('peer', i, 'pool', [(e['transaction']['verboseData']['transactionId'],
                      published.get(e['transaction']['payload']), e['fee']) for e in entries], file=sys.stderr)
            raise
        view = before
        for blue in range(prefix+7, prefix+13):
            view = step(view)
            block = block_read(clients[0], view['sink'], transactions=True)
            require(block['header']['blueScore'] == blue, 'unexpected carrying height')
            for tx in block['transactions']:
                row = rows.get(tx['verboseData']['transactionId'])
                if row is None:
                    continue
                original = dirs[row['slot']] / 'outbox' / row['outbox']
                require(bytes.fromhex(tx['payload']) == original.read_bytes(), 'block payload differs from signed Ready')
                require('carryingBlock' not in row, 'duplicate Ready on selected chain')
                row['carryingBlock'] = view['sink']
                row['blueScore'] = blue
            if all('carryingBlock' in row for row in rows.values()):
                break
        require(all('carryingBlock' in row for row in rows.values()), 'Ready missing before qualification cutoff')
        final = step(view)
        for txid, row in rows.items():
            evidence = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=before['sink'], transactionId=txid),
                                            maximum_chain_blocks=8) for c in clients]
            require(len({e['acceptingBlock'] for e in evidence}) == 1, 'peers disagree on Ready acceptance')
            row['acceptingBlock'] = evidence[0]['acceptingBlock']
        groups = quorum_support(rows, dirs, meta['rounds'], before['sink'], prefix) if quorum else []
        execution = None
        preparation = None
        if quorum:
            ready_cut = final
            blue = block_read(clients[0], ready_cut['sink'])['header']['blueScore']
            for _ in range(blue, prefix+13):
                ready_cut = step(ready_cut)
            require(block_read(clients[0], ready_cut['sink'])['header']['blueScore'] == prefix+13, 'missed preparation parent')
            packet = (b'TB1PRE01' + bytes([7, 7]) + (config / 'plan.borsh').read_bytes()).hex()
            funding = json.loads((dirs[0] / 'ready-fees.json').read_text())['preparation']['outpoint']
            def funded_preparation():
                entries = clients[0].call('getMempoolEntries', dict(includeOrphanPool=False, filterTransactionPool=False))['mempoolEntries']
                matches = [e for e in entries if e['transaction']['payload'] == packet]
                if not matches:
                    return None
                require(len(matches) == 1, 'duplicate preparation')
                entry = matches[0]
                tx = entry['transaction']
                require(len(tx['inputs']) == len(tx['outputs']) == 1 and 0 < entry['fee'] <= 1_000_000, 'unexpected preparation fee')
                prev = tx['inputs'][0]['previousOutpoint']
                require(f"{prev['transactionId']}:{prev['index']}" == funding, 'wrong preparation input')
                return dict(transactionId=tx['verboseData']['transactionId'], fee=entry['fee'], parent=ready_cut['sink'])
            preparation = wait_until(time.monotonic()+30, funded_preparation)
            carrying = step(ready_cut, preparation['transactionId'])
            block = block_read(clients[0], carrying['sink'], transactions=True)
            require(block['header']['blueScore'] == prefix+14 and any(tx['payload'] == packet for tx in block['transactions']),
                    'preparation absent at scheduled blue score')
            payload = bytes.fromhex(block['transactions'][0]['payload'])
            extra = payload[19 + payload[18]:]
            audit = f"submitted preparation {preparation['transactionId']} parent {ready_cut['sink']} commitment {extra[:64].hex()}"
            require(len(extra) >= 64 and audit in (clock.directory / 'peer-0.log').read_text(),
                    'coinbase commitment differs from the funded holder qualification')
            final = step(carrying)
            evidence = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=ready_cut['sink'],
                                                    transactionId=preparation['transactionId']), maximum_chain_blocks=2) for c in clients]
            require(all(e['acceptingBlock'] == final['sink'] for e in evidence), 'preparation acceptance disagreement')
            state_path = work / 'preparation.borsh'
            with state_path.open('xb') as out:
                states = [pinned_carriage(clients[0], final['sink'], out)]
            states.extend(pinned_carriage(c, final['sink']) for c in clients[1:])
            require(states[0]['parent'] == carrying['sink'] and all(state == states[0] for state in states),
                    'peers disagree on the prepared PALW state')
            restored = json.loads(subprocess.check_output([generator, '--read-preparation', config, profile, state_path,
                                                           carrying['sink'], states[0]['root']], timeout=45))
            require(restored['committedRoot'] == block_read(clients[0], final['sink'])['header']['palwStateRoot']
                    and restored['committedRoot'] != states[0]['root'], 'preparation state does not open the Rule E header')
            require(restored['marker'] == extra[:64].hex() and restored['rounds'] == meta['rounds']
                    and restored['dealers'] == [[0, 1, 2], [0, 1, 2]], 'retained qualifications differ from the preparation')
            preparation.update(state=states[0], retained=restored)
            preparation.update(carryingBlock=carrying['sink'], acceptingBlock=final['sink'], marker=extra[:64].hex())
            change_tx, = [tx for tx in block['transactions'] if tx['verboseData']['transactionId'] == preparation['transactionId']]
            change, = change_tx['outputs']
            accepting_daa = block_read(clients[0], final['sink'])['header']['daaScore']
            close_parent = step(final)
            require(block_read(clients[0], close_parent['sink'])['header']['blueScore'] == prefix+16, 'missed EXEC close parent')
            if paid:
                return finish_paid(final['sink'])
            signed = json.loads(subprocess.check_output([generator, '--build-close', config, profile, state_path,
                carrying['sink'], states[0]['root'], close_parent['sink'], preparation['transactionId'],
                json.dumps(change), str(accepting_daa)], timeout=45))
            txid, tx = signed['transactionId'], signed['transaction']
            require(tx['inputs'][0]['previousOutpoint'] == dict(transactionId=preparation['transactionId'], index=0)
                    and change['value'] - tx['outputs'][0]['value'] == 1_000_000, 'wrong EXEC close funding')
            reply = clients[0].call('submitTransaction', dict(transaction=tx, allowOrphan=False))
            require(reply['transactionId'] == txid, 'unexpected EXEC close transaction ID')
            close = step(close_parent, txid)
            mined = block_read(clients[0], close['sink'], transactions=True)
            require(mined['header']['blueScore'] == 17 and any(t['verboseData']['transactionId'] == txid and
                    t['payload'] == tx['payload'] for t in mined['transactions']), 'EXEC close absent at scheduled score')
            cb = bytes.fromhex(mined['transactions'][0]['payload'])
            require(cb[19 + cb[18]:][:64].hex() == signed['freeze'], 'EXEC freeze differs from registration')
            final = step(close)
            evidence = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=close_parent['sink'],
                transactionId=txid), maximum_chain_blocks=2) for c in clients]
            require(all(e['acceptingBlock'] == final['sink'] for e in evidence), 'EXEC close acceptance disagreement')
            path = work / 'close.borsh'
            with path.open('xb') as stream:
                closed = pinned_carriage(clients[0], final['sink'], stream)
            require(closed['parent'] == close['sink'] and all(pinned_carriage(c, final['sink']) == closed for c in clients[1:]),
                    'EXEC close post-state disagreement')
            receipt = json.loads(subprocess.check_output([generator, '--read-close', config, profile, path, close['sink'],
                                                         closed['root']], timeout=45))
            committed = block_read(clients[0], final['sink'])['header']['palwStateRoot']
            require(committed != closed['root'] and receipt == dict(block=close['sink'], preparation=carrying['sink'],
                    freeze=signed['freeze'], committedRoot=committed),
                    'selected receipt differs from signed EXEC close')
            close_daa = mined['header']['daaScore']
            def settlement_at_close(client):
                result = client.call('getPalwSettlement', dict(daaScore=close_daa))
                snapshot, readiness = result['nativeSettlement'], result['nativeReadiness']
                require(result['daaScore'] == close_daa and snapshot['generation'] == readiness['generation'] == final['sink']
                        and snapshot['rulesetId'] == expected['consensusParamsId']
                        and snapshot['policyId'] == manifests[0]['retirement']['policyId']
                        and snapshot['retirementDaa'] == result['dnsRetiredAt'] == manifests[0]['retirement']['activationDaa']
                        and snapshot['safe'] == readiness['safe'] and snapshot['stop'] == readiness['stop']
                        and snapshot['finalized'] == readiness['finalized']['finalized'],
                        'EXEC maturity reading differs from pinned tip')
                return dict(snapshot=snapshot, readiness=readiness)
            maturity = settlement_at_close(clients[0])
            require(all(settlement_at_close(c) == maturity for c in clients[1:]), 'EXEC maturity disagrees across peers')
            funding = json.loads((dirs[0] / 'ready-fees.json').read_text())
            fee_config = funding['publication']
            reserved = fee_config['batch_outpoints'] + fee_config['certificate_outpoints'] + [funding['panel_close']['outpoint']]
            require(len(set(reserved)) == 5, 'PANEL close, batch and certificate fees must have distinct inputs')
            def no_publication_spend(transactions):
                spends = {f"{point['transactionId']}:{point['index']}"
                          for transaction in transactions for tx_input in transaction['inputs']
                          for point in [tx_input['previousOutpoint']]}
                require(spends.isdisjoint(reserved), 'publication fee spent before close matured')
            def check_pool(client):
                entries = client.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
                no_publication_spend(e['transaction'] for e in entries)
            at = final['sink']
            for height in range(18, 0, -1):
                block = block_read(clients[0], at, transactions=True)
                require(block['header']['blueScore'] == height, 'unexpected selected prefix in fee audit')
                no_publication_spend(block['transactions'])
                at = block['verboseData']['selectedParentHash']
            require(at == meta['genesis'], 'incomplete pre-maturity fee audit')
            for client in clients:
                check_pool(client)
            execution = dict(reservedPublicationInputs=reserved, transactionId=txid, fee=1_000_000, funding=preparation['transactionId'] + ':0',
                             registrationKey=signed['registrationKey'], selectedParent=close_parent['sink'],
                             acceptingBlock=final['sink'], state=closed, receipt=receipt, nativeMaturity=maturity)
        if maturity_schedule:
            cut = json.loads(subprocess.check_output([
                generator, '--read-verifier-cut', config, profile, work / 'close.borsh', receipt['block'], closed['root'],
            ], timeout=45))
            require(cut['committedRoot'] == receipt['committedRoot'] and cut['ageEligibleByDeadline'] > 0
                    and cut['execDeadlineExclusive'] == meta['windows'][0][2], 'no age-eligible verifier before expiry')
            execution.update(verifierCut=cut, windows=meta['windows'], pruningDepth=meta['pruningDepth'],
                             finalityDepth=meta['finalityDepth'])
        for peer in clock.peers.values():
            peer['child'].send_signal(signal.SIGINT)
        exits = [peer['child'].wait(timeout=20) for peer in clock.peers.values()]
        require(exits == [0] * 4, 'node shutdown failed')
        if execution:
            # Reopen the same DBs and custody directories at the last observed
            # time. No peer has a mining permit or a configured heartbeat miner.
            for client in clients:
                client.close()
            restart = stack.enter_context(ProtectedHistoricalClock(work / 'reopen-clock', meta['genesis'], meta['genesisMs'],
                                                                   clock.current, profile=profile))
            for i, args in enumerate(restart_args):
                restart.start_peer(f'peer-{i}', binary, args)
            restart.seal(timeout=60)
            deadline = time.monotonic() + 150
            for client_port in ports[12:]:
                def online():
                    restart._alive()
                    return connect(client_port)
                with closing(wait_until(deadline, online)) as client:
                    require(agreed([client], expected)['sink'] == final['sink'], 'cold reopen selected a different sink')
                    require(pinned_carriage(client, final['sink']) == closed, 'cold reopen changed the EXEC close state')
                    require(settlement_at_close(client) == maturity, 'cold reopen changed the EXEC maturity reading')
                    check_pool(client)
            require(all(not list((d / 'outbox').glob('*.tb1rel')) for d in dirs), 'early release at cold reopen')
            for peer in restart.peers.values():
                peer['child'].send_signal(signal.SIGINT)
            codes = [peer['child'].wait(timeout=20) for peer in restart.peers.values()]
            require(codes == [0] * 4, 'cold reopen shutdown failed')
            execution['coldReopen'] = dict(verifiedPeers=4, sink=final['sink'], stateSha256=closed['sha256'],
                                           releasePackets=0, nodeExitCodes=codes)
        return dict(**expected, profile=profile, nodeExitCodes=exits, observedDivergentTips=sorted(retried), selectedThroughConsistent=selected, terminalSink=final['sink'],
                    holderCount=4, feeSplits=split_acceptance, support=groups, preparation=preparation, execClose=execution, readyPackets=len(published), transactions=rows, skipProofOfWork=manifests[0]['skipProofOfWork'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('node', 'generator', 'work'):
        parser.add_argument('--'+option, type=Path, required=True)
    parser.add_argument('--metal', action='store_true', help='use the local bounded Metal nonce search')
    parser.add_argument('--profile', choices=['tb1-v1', 'tb1-native-v1', 'tb1-short-v1', *PAID_PROFILES], default='tb1-native-v1')
    parser.add_argument('--maturity-schedule', action='store_true', help='pin later release deadlines in a fresh quorum genesis')
    parser.add_argument('--paid-job', type=Path, help='fresh three-peer paid trial JSON with artifact, tokenizer, job, limits, '
                        'price_limits, decode_limit, max_leaves, deadline_exclusive, quote_deadline, timeout, max_blocks, fee_cap, node_cap_bytes; max_total_blocks caps the entire fresh native-maturity run (defaults to max_blocks); launch_award=true with stopped_reader extends through stopped UTXO comparison')
    parser.add_argument('--quorum', action='store_true', help='fund three holders for each of three dealers in both rounds')
    parser.add_argument('--require-producer-claim', action='store_true', help='verify a new attempt claim on all four peers')
    parser.add_argument('--producer-prefix', type=Path, help='replay retained heartbeat bodies before a producer claim regression')
    parser.add_argument('--independent-panels', action='store_true', help='run the three other peers as independently funded panel seats')
    resume_group = parser.add_mutually_exclusive_group()
    resume_group.add_argument('--resume-paid-before-original', '--resume-paid-publication', type=Path,
                              help='reopen the original data work after accepted close, recovering journaled Original, Replay and Final')
    resume_group.add_argument('--resume-paid', type=Path, help='reopen the original three stopped DBs and TB1 custody from stop_at_mature')
    resume_group.add_argument('--resume-producer', type=Path, help='observe ordinary bonded production from a saved EXEC close')
    resume_group.add_argument('--resume-exec-window', type=Path, help='copy closed peer DBs and reuse enrolled holders to test EXEC expiry')
    args = parser.parse_args()
    source = args.resume_paid_before_original or args.resume_paid or args.resume_producer or args.resume_exec_window
    require(not (args.resume_paid or args.resume_paid_before_original) or args.paid_job, '--resume-paid requires --paid-job')
    require(not args.paid_job or not (args.resume_producer or args.resume_exec_window), 'use --resume-paid for a paid checkpoint')
    result = run(args.node.resolve(strict=True), args.generator.resolve(strict=True), args.work.resolve(), args.metal, args.profile, args.quorum,
                 source.resolve(strict=True) if source else None, bool(args.resume_producer), args.maturity_schedule, args.require_producer_claim, args.producer_prefix, args.independent_panels, args.paid_job, bool(args.resume_paid_before_original))
    (args.work / 'result.json').write_text(json.dumps(result, indent=2)+'\n')
    if args.require_producer_claim:
        require(result['acceptedAttempt'] is not None, 'bounded producer run ended without a verified attempt claim')
    print(json.dumps(result))
