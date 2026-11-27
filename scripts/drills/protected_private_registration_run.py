"""Start owned loopback peers and run protected registration on their chain."""
import argparse
from contextlib import ExitStack, contextmanager
from functools import partial
import hashlib
import json
import os
import shutil
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from uuid import uuid4

from misaka_wrpc_json import WsRpc
from palw_devnet_live import native_view
from rfc12_acceptance_observe import rfc12_state_value, sha256_file
from protected_claim_observation import (
    ClaimReadBusy, HostClaimReadBusy, read_claim_detail, block_read, chain_read, expectation_from_studio, hash64, observe, observe_claim_progress, panel_approval_candidates, receipt_from_producer_log,
    require, require_gate_c_status, unsigned, validate_receipt_observation,
)
from protected_historical_clock import HEARTBEAT_INTERVAL_MS, ProtectedHistoricalClock, checkpoint_db_preset
from protected_inventory_acceptance import AcceptancePending, observe_transaction
from protected_registration_workflow import ContextMoved, RegistrationWorkflow, chain_identity, completed_registration_on_peers, next_control, registration_status, write_new


# The protected receipt spend horizon is at most DISPUTE_WINDOW_DAA in
# palw_court_policy_v1.rs, measured from the recorded original acceptance.
PROTECTED_HARD_WINDOW_DAA = 10_000
# This audit counts selected blocks, including heartbeats that spend no DAA.
# A claim can remain valid after the observer's ordinary 12,000-block bound.
PROTECTED_LIFECYCLE_SCAN_BLOCKS = 50_000


@contextmanager
def requested_heartbeat_slot(clock, before, enabled=True):
    # Publish the parent's request before the clock wakes the miner.
    path = clock.directory / f"heartbeat-slot-{before['sink']}-{before['virtualDaaScore']}.request" if enabled else None
    if path is not None:
        path.touch()
    try:
        yield
    finally:
        if path is not None:
            path.unlink(missing_ok=True)


def acknowledge_requested_slot(clock, before, max_gap_ms=HEARTBEAT_INTERVAL_MS):
    """Acknowledge the miner's own slot boundary on the same private chain."""
    try:
        with (clock.directory / 'heartbeat-slot.json').open('rb') as stream:
            raw = stream.read(1025)
        if len(raw) > 1024:
            return None
        reply = json.loads(raw)
    except (ValueError, OSError):
        return None
    if not isinstance(reply, dict) or reply.get('sink') != before['sink'] or reply.get('daa') != before['virtualDaaScore']:
        return None
    target = reply.get('opensMs')
    if (type(target) is not int or not clock.current < target <= clock.current + max_gap_ms
            or target > time.time_ns() // 1_000_000):
        return None
    return clock.advance_to(min(target, clock.current + HEARTBEAT_INTERVAL_MS))


def wait_until(deadline, read):
    while time.monotonic() < deadline:
        result = read()
        if result is not None:
            return result
        time.sleep(0.1)
    raise TimeoutError('isolated peer readiness or DAA progression timed out')


def submit_retained_block(client, block):
    # A connected peer can already report the retained tip while its initial
    # block download is still resolving. The surrounding agreement check
    # keeps the clock on the same parent until every peer actually selects it.
    # Receipt propagation is under test. Let the producer and its P2P peers
    # deliver and select it before the separate post-selection audit.
    if block['header']['powAlgoId'] == 7:
        return
    reply = client.call('submitBlock', dict(block=block, allowNonDAABlocks=False))
    report = reply['report']
    waiting_for_ibd = report['type'] == 'reject' and report.get('reason') == 'isInIBD'
    require(report['type'] == 'success' or waiting_for_ibd, f'native retry refused the retained block: {reply}')


def retry_retained_sink(clients, views, *, relay_missing=False):
    """Retry retained blocks and optionally relay a missing direct child to an owned peer."""
    tips = sorted(views[0]['tipHashes'])
    sinks = {view['sink'] for view in views}
    if len(tips) == 2 and sinks == set(tips) and all(
            sorted(v['tipHashes']) == tips and v['virtualDaaScore'] == views[0]['virtualDaaScore'] for v in views):
        # Both bodies already reached every peer. Retry both through normal consensus when
        # local preparation left identical DAGs with differing virtual selections.
        siblings = [block_read(clients[0], h, transactions=True) for h in tips]
        if siblings[0]['verboseData']['selectedParentHash'] == siblings[1]['verboseData']['selectedParentHash']:
            for child in siblings:
                for client in clients:
                    submit_retained_block(client, child)
            return
    for source in sorted(range(len(views)), key=lambda i: views[i]['virtualDaaScore'], reverse=True):
        best = views[source]
        sink = best['sink']
        targets = [(client, view) for client, view in zip(clients, views)
                   if view['sink'] != sink and view['virtualDaaScore'] <= best['virtualDaaScore']
                   and (sink in view['tipHashes'] or relay_missing and view['tipHashes'] == [view['sink']])]
        if not targets:
            continue
        block = block_read(clients[source], sink, transactions=True)
        if not block['verboseData']['isChainBlock']:
            continue
        for client, view in targets:
            # Adjacent DAG blocks can share a DAA score. Only retry a direct child at a tie.
            direct_only = sink not in view['tipHashes'] or view['virtualDaaScore'] == best['virtualDaaScore']
            if direct_only and block['verboseData']['selectedParentHash'] != view['sink']:
                continue
            submit_retained_block(client, block)


def retry_shared_child(clients, views):
    """Revalidate a single retained child, including on peers still advertising its parent."""
    best = views[0]
    children = {tip for view in views for tip in view['tipHashes'] if tip != best['sink']}
    if len(children) != 1 or any(view['sink'] != best['sink'] for view in views):
        return False
    child_hash, = children
    source = next(client for client, view in zip(clients, views) if child_hash in view['tipHashes'])
    child = block_read(source, child_hash, transactions=True)
    if child['verboseData']['selectedParentHash'] != best['sink'] or child['verboseData']['isChainBlock']:
        return False
    for client in clients:
        submit_retained_block(client, child)
    return True


def relay_registered_control(source, miner, txid, timeout, check_context):
    """Relay the exact signed transaction, including any unconfirmed change it spends."""
    until = time.monotonic() + timeout

    def entry(client, transaction_id):
        try:
            result = client.call('getMempoolEntry', dict(
                transactionId=transaction_id, includeOrphanPool=True, filterTransactionPool=False))['mempoolEntry']
        except RuntimeError as error:
            if 'not found' not in str(error):
                raise
            return None
        return result if not result['is_orphan'] else None

    relayed = set()

    def transfer(transaction_id, known, ancestors):
        if transaction_id in relayed or entry(miner, transaction_id) is not None:
            return
        require(len(ancestors) < 64 and transaction_id not in ancestors, 'invalid tokenizer funding ancestry')
        require(time.monotonic() < until, 'tokenizer relay timed out')
        tx = known['transaction']
        require(tx['verboseData']['transactionId'] == transaction_id, 'tokenizer relay transaction ID changed')
        for tx_input in tx['inputs']:
            parent_id = tx_input['previousOutpoint']['transactionId']
            pending = entry(source, parent_id)
            if pending is not None:
                transfer(parent_id, pending, ancestors | {transaction_id})
        try:
            reply = miner.call('submitTransaction', dict(transaction=tx, allowOrphan=False))
        except RuntimeError as error:
            if f'transaction {transaction_id} was already accepted by the consensus' not in str(error) and entry(miner, transaction_id) is None:
                raise
        else:
            require(reply['transactionId'] == transaction_id, 'tokenizer miner returned another transaction')
        relayed.add(transaction_id)

    while time.monotonic() < until:
        if check_context():
            if entry(miner, txid) is not None:
                return
            signed = entry(source, txid)
            if signed is not None:
                transfer(txid, signed, set())
                return
        time.sleep(0.1)
    raise TimeoutError('tokenizer control did not reach the heartbeat miner before the clock step')


def stop_child(child):
    if child.poll() is None:
        child.terminate()
    try:
        child.wait(timeout=10)
    except subprocess.TimeoutExpired:
        child.kill()
        child.wait()


def start_provider(config, output, stack, timeout):
    executable = Path(config['executable'])
    port = unsigned(config['port'], 16)
    max_store = unsigned(config['maxStoreGiB'])
    require(executable.is_absolute() and executable.is_file() and port > 0 and 0 < max_store < 2**34,
            'invalid owned evidence provider configuration')
    url = f'http://127.0.0.1:{port}'
    with (output / 'provider.log').open('xb') as log:
        child = subprocess.Popen(
            [str(executable), 'serve', '--root', str(output / 'evidence'),
             '--listen', f'127.0.0.1:{port}', '--max-store-gb', str(max_store)],
            stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
        )
    stack.callback(stop_child, child)

    def ready():
        require(child.poll() is None, 'evidence provider exited before listening')
        with (output / 'provider.log').open() as log:
            for line in log:
                try:
                    event = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if event.get('event') == 'serving':
                    require(event.get('url') == url, 'evidence provider listened at another URL')
                    return url
        return None

    return wait_until(time.monotonic() + timeout, ready)


def registration_peer(config, bootstrap):
    """Use the peer that advertises the registrant's locally reserved Panel float."""
    registration = config['registration']
    seats = bootstrap['seats']
    owners = [index for index, peer in enumerate(config['peers']) if 'seat' in peer
              and any(seats[seat]['bond']['bondOutpoint'] == registration['bond']
                      for seat in [peer['seat'], *peer.get('extraSeats', [])])]
    require(len(owners) == 1, 'registrant must have exactly one owned seat peer')
    return owners[0]


def independent_funding(rpc, bond, minimum, *, require_reservation=True, transaction=None):
    """Verify this signer can fund carriers while its Panel float stays reserved."""
    facts = rpc.call('getPalwProducerFacts', dict(classId='', bondTransactionId='', bondIndex=0, withBond=False))
    locked = set(facts['lockedBondOutpoints'])
    float_outpoint = bond['feeFloatOutpoint']
    if require_reservation:
        require(float_outpoint in locked, 'signer RPC does not expose its reserved Panel float')
    locked.update((float_outpoint, bond['bondOutpoint']))
    entries = rpc.call('getUtxosByAddresses', dict(addresses=[bond['address']]))['entries']
    for entry in entries:
        outpoint, utxo = entry['outpoint'], entry['utxoEntry']
        if transaction is not None and outpoint['transactionId'] != transaction:
            continue
        name = f"{outpoint['transactionId']}:{outpoint['index']}"
        if name not in locked and not utxo['isCoinbase'] and unsigned(utxo['amount']) > minimum:
            return dict(outpoint=name, amountSompi=utxo['amount'])


def require_independent_funding(rpc, bond, minimum, *, require_reservation=True):
    funding = independent_funding(rpc, bond, minimum, require_reservation=require_reservation)
    if funding is not None:
        return funding
    raise ValueError('signer needs a separate confirmed carrier funding output')


def fund_private_carriers(output, registration, bootstrap, expected, peers, clients, recipients, step):
    """Fund fresh isolated signers through the wallet and confirm on every peer."""
    salt = bytes.fromhex(registration['salt'])
    require(len(salt) == 32 and any(salt), 'private carrier funding needs an explicit 32-byte genesis salt')
    salt_id = hashlib.blake2b(salt, digest_size=8, key=b'misaka-palw-drill-salt-id/v1').hexdigest()
    require(salt_id == bootstrap['profile']['saltId'], 'private carrier funding salt differs from the bootstrap')
    main = bootstrap['main']
    key = Path(registration['bootstrap']).parent / main['seedFile']
    cli = Path(registration['cli'])
    require(key.is_absolute() and key.is_file() and cli.is_absolute() and cli.is_file(),
            'private carrier funding needs the exported main key and wallet CLI')
    for label, owner, bond, minimum in recipients:
        existing = independent_funding(clients[owner], bond, minimum, require_reservation=False)
        if existing is not None:
            continue
        amount = unsigned(max(10_000_000_000, minimum + 1))
        whole, fraction = divmod(amount, 100_000_000)
        dag, _ = chain_identity(clients[owner], expected)
        origin = dict(expected, version=1, scanFromBlock=dag['sink'])
        directory = output / ('fund-' + label)
        directory.mkdir(mode=0o700)
        write_new(directory / 'intent.json',
                  dict(origin, recipient=bond['address'], amountSompi=amount))
        command = [str(cli), '--network', 'testnet-12', '--output', 'json',
                   '--rpc', f"127.0.0.1:{peers[owner]['borsh']}",
                   '--palw-drill-genesis-salt', registration['salt'], 'wallet', 'send',
                   '--key-file', str(key), '--to', bond['address'],
                   '--amount', f'{whole}.{fraction:08d}', '--yes']
        with (directory / 'wallet.stdout').open('xb') as out, (directory / 'wallet.stderr').open('xb') as err:
            subprocess.run(command, stdin=subprocess.DEVNULL, stdout=out, stderr=err, check=True,
                           timeout=registration['commandTimeoutSeconds'])
        result = json.loads((directory / 'wallet.stdout').read_text())
        require(result['ok'] is True and result['dryRun'] is False and result['amountSompi'] == amount
                and result['from'] == main['address'] and result['to'] == bond['address'],
                'wallet response differs from private carrier funding intent')
        txid = hash64(result['txid'])
        # Keep the exact signed bytes while they are still in the funded peer's
        # pool. A restart may discard unconfirmed transactions.
        try:
            entry = clients[owner].call('getMempoolEntry', dict(transactionId=txid,
                includeOrphanPool=False, filterTransactionPool=False))['mempoolEntry']
        except RuntimeError as error:
            if 'not found' not in str(error):
                raise
        else:
            require(entry['transaction']['verboseData']['transactionId'] == txid, 'unexpected funding transaction')
            write_receipt_checkpoint(directory / 'signed.json', entry['transaction'])
        observation = dict(origin, transactionId=txid)
        while True:
            try:
                accepted, funds = [], []
                for rpc in clients:
                    row = observe_transaction(rpc, observation)
                    fund = independent_funding(rpc, bond, minimum, require_reservation=False, transaction=txid)
                    _, after = chain_identity(rpc, expected)
                    if row['context'] != list(after):
                        raise ContextMoved('peer moved during private carrier funding readback')
                    accepted.append(row)
                    funds.append(fund)
                if (all(row['acceptingBlock'] == accepted[0]['acceptingBlock'] for row in accepted)
                        and funds[0] is not None and all(fund == funds[0] for fund in funds)
                        and funds[0]['amountSompi'] == amount):
                    write_new(directory / 'acceptance.json', dict(accepted=accepted, outputs=funds))
                    break
            except (AcceptancePending, ContextMoved):
                pass
            step()


def resume_pending_funding(source, output, registration, bootstrap, expected, peers, clients, recipients, step):
    """Finish confirming an already submitted payment before registration resumes."""
    history = [source]
    while (source / 'warmup-resume.json').exists():
        source = Path(json.loads((source / 'warmup-resume.json').read_bytes())['source'])
        history.append(source)
    if any((run_dir / 'carrier-funding.json').exists() for run_dir in history):
        return
    for label, owner, bond, minimum in recipients:
        if independent_funding(clients[owner], bond, minimum, require_reservation=False):
            continue
        directories = [run_dir / ('fund-' + label) for run_dir in history if (run_dir / ('fund-' + label)).exists()]
        if not directories:
            fund_private_carriers(output, registration, bootstrap, expected, peers, clients,
                                  [(label, owner, bond, minimum)], step)
            continue
        require(len(directories) == 1, f'ambiguous {label} funding history')
        directory = directories[0]
        require((directory / 'wallet.stdout').is_file(), f'no confirmed {label} funding or saved wallet submission')
        wallet = json.loads((directory / 'wallet.stdout').read_bytes())
        require(wallet['ok'] and not wallet['dryRun'] and wallet['to'] == bond['address'],
                'unexpected saved private funding recipient')
        txid = hash64(wallet['txid'])
        signed = directory / 'signed.json'
        for attempt in range(8):
            if all(independent_funding(c, bond, minimum, require_reservation=False, transaction=txid) for c in clients):
                break
            if attempt == 1 and signed.is_file():
                tx = json.loads(signed.read_bytes())
                require(tx['verboseData']['transactionId'] == txid, 'funding checkpoint transaction changed')
                try:
                    reply = clients[0].call('submitTransaction', dict(transaction=tx, allowOrphan=False))
                    require(reply['transactionId'] == txid, 'funding resubmission id changed')
                except RuntimeError:
                    pending = clients[0].call('getMempoolEntry', dict(transactionId=txid,
                        includeOrphanPool=False, filterTransactionPool=False))['mempoolEntry']
                    require(pending['transaction']['verboseData']['transactionId'] == txid, 'funding carrier unavailable')
            step()
        else:
            raise ValueError(f'confirmed {label} funding unavailable for saved transaction {txid}')


def apply_fee_outpoints(bootstrap, overrides):
    """Use the same starting fee outputs in node arguments and signer funding checks."""
    if not overrides:
        return
    seats = bootstrap['seats']
    require(set(overrides) <= {str(i) for i in range(len(seats))}, 'unknown fee-output seat')
    used = set()
    for index, seat in enumerate(seats):
        bond = seat['bond']
        outpoint = overrides.get(str(index), bond['feeFloatOutpoint'])
        tx, separator, ordinal = outpoint.partition(':')
        hash64(tx)
        require(separator and ordinal.isascii() and ordinal.isdecimal()
                and str(int(ordinal)) == ordinal and int(ordinal) < 2**32, 'invalid fee output index')
        require(outpoint not in used, 'duplicate seat fee output')
        used.add(outpoint)
        bond['feeFloatOutpoint'] = outpoint


def studio_peer_plan(config, bootstrap):
    """Resolve the executor and replay inputs before starting the chain."""
    studio = config['studio']
    producer = unsigned(studio['producerPeer'])
    peers = config['peers']
    require(producer < len(peers) and 'seat' in peers[producer],
            'receipt producer must be an owned bonded peer')
    bond = bootstrap['seats'][unsigned(peers[producer]['seat'])]['bond']
    key = (Path(config['registration']['bootstrap']).parent / bond['seedFile']).resolve()
    settings = json.loads(Path(studio['settings']).read_text())['node']
    prompt = settings['free_prompt']
    require(prompt['bond'] == bond['bondOutpoint'] and Path(settings['producer_key_path']).resolve() == key,
            'Studio executor must be the owned receipt producer')
    artifact = Path(prompt['artifact'])
    require(artifact.is_absolute() and artifact.is_file(), 'Panel requires the exact Studio class artifact')
    require(any('seat' in peer for index, peer in enumerate(peers) if index != producer),
            'the run needs an owned Panel peer distinct from the Studio producer')
    return producer, bond['bondOutpoint'], artifact


def isolated_replay_holding(output, artifact, raw, ledger_run=None):
    """Prepare the adjacent tokenizer that the native Panel opens during replay."""
    sibling = artifact.with_name('tokenizer.json')
    if sibling.is_file() and (sibling.samefile(raw) or sha256_file(sibling) == sha256_file(raw)):
        return artifact
    require(artifact.name != 'tokenizer.json', 'invalid class artifact name')
    if ledger_run is not None:
        # Every resume already depends on this run for the peer databases.
        # The native replay reader only opens the model and its tokenizer for reading.
        held = ledger_run / 'seat-model' / artifact.name
        tokenizer = held.with_name('tokenizer.json')
        if (held.is_file() and tokenizer.is_file() and sha256_file(held) == sha256_file(artifact)
                and sha256_file(tokenizer) == sha256_file(raw)):
            return held
    holding = output / 'seat-model'
    holding.mkdir(mode=0o700)
    for source, name in ((artifact, artifact.name), (raw, 'tokenizer.json')):
        destination = holding / name
        shutil.copyfile(source, destination)
        require(sha256_file(destination) == sha256_file(source), 'local replay holding copy differs')
    return holding / artifact.name


def warmup_checkpoint(config, previous, bootstrap, *, inventory=False, tokenizer=False, studio=False, admitted=False, settlement=False, after_ticket_loss=False, queued=False):
    """Resume only native warmup from the original owned databases."""
    require(previous.is_absolute() and previous.is_dir(), 'warmup run must be an absolute existing directory')
    require(json.loads((previous / 'run.json').read_text()) == config,
            'warmup configuration differs from the original run')
    if studio or admitted or queued:
        studio_dir = previous / 'studio'
        completed = previous / 'result.json'
        require((previous / 'registration-result.json').is_file(), 'Studio registration is missing')
        if after_ticket_loss:
            require(admitted and not settlement, 'next inference requires an admitted terminal loss')
            loss = json.loads((studio_dir / 'ticket-loss.json').read_bytes())
            exit_status = json.loads((previous / 'exit.json').read_bytes())
            original = json.loads((studio_dir / 'original.json').read_bytes())
            require(exit_status == dict(status='ticket-lost', exitCode=3) and json.loads(completed.read_bytes()) == loss
                    and loss['status'] == 'ticket-lost' and loss['expected'] == original['expected']
                    and loss['original'] == original['origin'] and len(loss['peers']) == len(config['peers'])
                    and len({peer['sink'] for peer in loss['peers']}) == 1
                    and all(peer['draw']['allLoseThroughDeadline'] and not peer['draw']['winningIndices']
                            and peer['draw'] == loss['peers'][0]['draw'] for peer in loss['peers']),
                    'next inference requires the same terminal losing draw on every peer')
        elif settlement:
            receipt_checkpoint(previous)
        else:
            require(not completed.exists(), 'Studio lifecycle already has a terminal result')
        if queued:
            from palw_devnet_studio import can_resume_committed
            require(can_resume_committed(previous / 'studio-queue') and not (studio_dir / 'original.json').exists(),
                    'queued claim requires a retained pre-sign refusal')
        elif admitted:
            require(all((studio_dir / name).is_file() for name in ('studio-run.json', 'studio-evidence.json', 'original.json')),
                    'claim resume requires the Studio job, signed rail evidence and native admission')
        else:
            require(not any((studio_dir / name).exists() for name in ('studio-run.json', 'studio-evidence.json', 'original.json'))
                    and not any(path.is_file() or path.is_symlink() for path in (studio_dir / 'fp-outbox').rglob('*')),
                    'the stopped Studio run may have submitted a claim')
    else:
        require(not any((previous / name).exists() for name in ('registration-result.json', 'studio', 'result.json')),
                'checkpoint already passed inventory registration')
        if tokenizer:
            require((previous / 'registration/active-open.json').exists() or any((previous / 'registration').glob('*-tkr-send-open.stdout')),
                    'tokenizer resume requires a submitted Open')
        elif inventory:
            require((previous / 'registration/inventory-open-submit-acceptance.json').is_file(),
                    'inventory resume requires an accepted Open')
        else:
            require(not (previous / 'registration').exists(), 'warmup resume requires a run that never began registration')
    profile = bootstrap['profile']
    source = previous
    visited = {source.resolve()}
    while (source / 'warmup-resume.json').is_file():
        source = Path(json.loads((source / 'warmup-resume.json').read_text())['source'])
        require(source.is_absolute() and source.is_dir() and source.resolve() not in visited,
                'warmup database source is invalid or circular')
        require(json.loads((source / 'run.json').read_text()) == config,
                'warmup database source differs from the original run')
        visited.add(source.resolve())
    paths = [source / f'peer-{index}' for index in range(len(config['peers']))]
    for path in paths:
        marker = path / 'rfc12-private-probe-v1.json'
        require(not path.is_symlink() and json.loads(marker.read_text()) == profile,
                'warmup peer database belongs to another private policy')
    clock = json.loads((previous / 'clock' / 'clock.json').read_text())
    require(clock['version'] == 1 and clock['genesis'] == profile['genesis'],
            'warmup clock names another chain')
    timestamp = unsigned(clock['timestampMs'])
    require(timestamp >= config['initialTimestampMs'], 'warmup clock predates its configured start')
    return paths, timestamp


def continue_active_tokenizer(checkpoint, workflow, clients, expected, relay_control):
    prior = checkpoint / 'registration'
    history = prior / 'active-open.json'
    origin = Path(json.loads(history.read_bytes())['origin']) if history.exists() else prior
    require(origin.parent.parent == checkpoint.parent and origin.name == 'registration', 'unexpected tokenizer origin')
    sent, = origin.glob('*-tkr-send-open.stdout')
    open_id = hash64(json.loads(sent.read_bytes())['openId'])
    draft, prepared = origin / 'tkr-draft', origin / 'tkr-prepared'
    body = (draft / 'open-body.borsh').read_bytes().hex()
    reads = [registration_status(client, expected, open_id, body) for client in clients]
    require(reads[0] and all(row == reads[0] for row in reads), 'tokenizer restart views disagree')
    action = next_control(reads[0])
    if action:
        name, slot = action
        for intent in prior.glob(f"*-tkr-send-{name.removesuffix('.tkr1')}-{slot}.intent.json"):
            response = json.loads(intent.with_suffix('').with_suffix('.stdout').read_bytes())
            txid = hash64(response['txid'])
            require(response['submitted'] and response['openId'] == open_id and response['reservedDaa'] == slot,
                    'inconsistent signed tokenizer submission')
            for client in clients:
                try:
                    client.call('getMempoolEntry', dict(transactionId=txid, includeOrphanPool=True, filterTransactionPool=False))
                except RuntimeError as error:
                    if 'not found' in str(error):
                        continue
                    raise
                raise ValueError(f'previous tokenizer transaction still in pool: {txid}')
    write_new(workflow.output / 'active-open.json', dict(origin=str(origin), openId=open_id, next=action,
              selected=reads[0]['acceptedParent'], received=sum(p['received'] for p in reads[0]['registration']['parts'])))
    return workflow.finish_tokenizer(open_id, draft, prepared, relay_control, resumed=True)


def run(config, output, after_registration=None, resume_warmup=None, *, resume_inventory=None,
        resume_tokenizer=None, tokenizer_clock_checkpoint=None, resume_active_tokenizer=None, isolated_node=None, resume_studio=None, resume_claim=None, resume_settlement=None, prepare_funding=False, node_build=None, after_ticket_loss=False, resume_queued=None, publish_run=None):
    require(sum(path is not None for path in (resume_warmup, resume_inventory, resume_tokenizer, resume_active_tokenizer, resume_studio, resume_claim, resume_settlement, resume_queued)) <= 1, 'choose one checkpoint')
    require(tokenizer_clock_checkpoint is None or resume_tokenizer is not None,
            'a separate clock checkpoint requires a tokenizer resume')
    if resume_queued is not None:
        resume_claim = resume_queued
    if resume_settlement is not None:
        resume_claim = resume_settlement
    require(resume_claim is None or ('studio' in config and after_registration is not None),
            'claim resume requires the Studio lifecycle')
    checkpoint = resume_claim or resume_studio or resume_tokenizer or resume_active_tokenizer or resume_inventory or resume_warmup
    require(not prepare_funding or (checkpoint is None and after_registration is None),
            'funding preparation requires a fresh run')
    registration = config['registration']
    bootstrap = json.loads(Path(registration['bootstrap']).read_text())
    apply_fee_outpoints(bootstrap, config.get('gateCFeeOutpoints', {}))
    profile = bootstrap['profile']
    require(bootstrap['kind'] == 'protected-private-bootstrap-keys'
            and bootstrap['releaseApproval'] is False and profile['releaseApproval'] is False
            and profile['skipProofOfWork'] is False, 'expected an isolated protected bootstrap')
    expected = dict(genesisHash=profile['genesis'], consensusParamsId=profile['consensusParamsId'])
    activation = unsigned(profile['protectedClaimPrivatePolicyV3']['activationDaa'])
    peers = config['peers']
    require(2 <= len(peers) <= 8, 'two to eight owned peers are required')
    ports = [peer[field] for peer in peers for field in ('p2p', 'grpc', 'borsh', 'json')]
    if 'provider' in config:
        ports.append(config['provider']['port'])
    if 'studio' in config:
        ports.append(config['studio']['port'])
        require('provider' in config, 'Studio lifecycle requires the owned provider')
    require(len(set(ports)) == len(ports) and all(unsigned(port, 16) > 0 for port in ports),
            'every loopback listener needs a distinct port')
    require(output.is_absolute(), 'an absolute fresh output directory is required')
    maximum_steps = unsigned(config['maximumClockSteps'])
    fund_from_genesis = config.get('fundCarriersFromPrivateGenesis', False)
    require(type(fund_from_genesis) is bool, 'fundCarriersFromPrivateGenesis must be a boolean')
    step_timeout = unsigned(config['stepTimeoutSeconds'])
    startup_timeout = unsigned(config.get('startupTimeoutSeconds', step_timeout))
    settle_seconds = unsigned(config['stepSettleSeconds'])
    owned_seats = []
    for peer in peers:
        extras = peer.get('extraSeats', [])
        require(type(extras) is list and (not extras or 'seat' in peer), 'extra seats require a primary seat')
        owned_seats.extend(unsigned(seat, 32) for seat in ([peer['seat']] if 'seat' in peer else []) + extras)
    require(len(set(owned_seats)) == len(owned_seats) and all(seat < len(bootstrap['seats']) for seat in owned_seats),
            'every seat must be exported and run on only one owned peer')
    registrant = registration_peer(config, bootstrap)
    registration_bond = next(seat['bond'] for seat in bootstrap['seats']
                             if seat['bond']['bondOutpoint'] == registration['bond'])
    registration = dict(registration, borshPort=peers[registrant]['borsh'], jsonPort=peers[registrant]['json'])
    producer, executor_bond, artifact = studio_peer_plan(config, bootstrap) if 'studio' in config else (None, None, None)
    require(maximum_steps > 0 and 0 < settle_seconds <= step_timeout <= 300 and startup_timeout > 0,
            'explicit clock limits are required')
    if checkpoint is None:
        appdirs = [output / f'peer-{index}' for index in range(len(peers))]
        initial_timestamp = config['initialTimestampMs']
    else:
        appdirs, initial_timestamp = warmup_checkpoint(config, checkpoint, bootstrap, inventory=resume_inventory is not None, tokenizer=resume_tokenizer is not None or resume_active_tokenizer is not None, studio=resume_studio is not None, admitted=resume_claim is not None, settlement=resume_settlement is not None, after_ticket_loss=after_ticket_loss, queued=resume_queued is not None)
    if tokenizer_clock_checkpoint is not None:
        clock_resume = json.loads((tokenizer_clock_checkpoint / 'warmup-resume.json').read_text())
        require(clock_resume['source'] == str(resume_tokenizer),
                'clock checkpoint does not resume the same tokenizer run')
        require(json.loads((tokenizer_clock_checkpoint / 'run.json').read_text()) == config,
                'clock checkpoint configuration differs from the tokenizer run')
        require(not any((tokenizer_clock_checkpoint / name).exists() for name in
                        ('registration-result.json', 'studio', 'result.json')),
                'clock checkpoint already passed tokenizer registration')
        require(not any((tokenizer_clock_checkpoint / 'registration').glob('*-tkr-send-*.intent.json')),
                'clock checkpoint may have submitted a different tokenizer control')
        clock = json.loads((tokenizer_clock_checkpoint / 'clock/clock.json').read_text())
        require(clock['version'] == 1 and clock['genesis'] == profile['genesis']
                and unsigned(clock['timestampMs']) >= initial_timestamp,
                'clock checkpoint does not advance the same private chain')
        initial_timestamp = clock['timestampMs']
    output.mkdir(mode=0o700)
    write_new(output / 'run.json', config)
    if artifact is not None and isolated_node is not None:
        artifact = isolated_replay_holding(output, artifact, Path(registration['rawTokenizer']), appdirs[0].parent if checkpoint else None)
    if node_build is not None:
        write_new(output / 'node-build.json', node_build)
    if checkpoint is not None:
        write_new(output / 'warmup-resume.json', dict(source=str(checkpoint), timestampMs=initial_timestamp))
    if resume_claim is not None:
        # The restarted provider continues serving the same retained inventory.
        store = (resume_claim / 'evidence').resolve(strict=True)
        require(store.is_dir(), 'checkpoint evidence store is unavailable')
        (output / 'evidence').symlink_to(store, target_is_directory=True)
    with ExitStack() as stack:
        provider = start_provider(config['provider'], output, stack, step_timeout) if 'provider' in config else None
        clock = stack.enter_context(ProtectedHistoricalClock(
            output / 'clock', profile['genesis'], bootstrap['genesisTimestampMs'], initial_timestamp))
        if publish_run is not None:
            publish_run()
        permit_path = clock.directory / 'heartbeat-permit.json' if isolated_node is not None else None
        node = isolated_node or config['node']
        for index, peer in enumerate(peers):
            args = [
                '--private-probe-salt=' + registration['salt'],
                '--private-probe-protected-policy=' + bootstrap['policyFile'],
                '--testnet', '--netsuffix=12', '--nodnsseed', '--outpeers=0', '--disable-upnp',
                '--unsaferpc', '--utxoindex', '--appdir=' + str(appdirs[index]),
                f"--listen=127.0.0.1:{peer['p2p']}", f"--rpclisten=127.0.0.1:{peer['grpc']}",
                f"--rpclisten-borsh=127.0.0.1:{peer['borsh']}", f"--rpclisten-json=127.0.0.1:{peer['json']}",
            ]
            if checkpoint is not None:
                preset = checkpoint_db_preset(tokenizer_clock_checkpoint or checkpoint, index)
                if preset:
                    args.append('--rocksdb-preset=' + preset)
            if index == 0:
                args.append('--palw-heartbeat-miner-address=' + bootstrap['workers']['heartbeat']['address'])
            if 'seat' in peer:
                seat_index = unsigned(peer['seat'], 32)
                bond = bootstrap['seats'][seat_index]['bond']
                key = Path(registration['bootstrap']).parent / bond['seedFile']
                require(key.is_absolute() and key.is_file(), 'exported seat key unavailable')
                args.extend([
                    '--palw-producer-key=' + str(key),
                    '--palw-producer-bond=' + bond['bondOutpoint'],
                    '--palw-fee-outpoint=' + bond['feeFloatOutpoint'],
                ])
                if provider:
                    args.append('--palw-evidence-provider-dir=' + provider)
                if artifact is not None:
                    args.append('--palw-class-artifact=' + str(artifact))
                for extra in peer.get('extraSeats', []):
                    other = bootstrap['seats'][extra]['bond']
                    other_key = Path(registration['bootstrap']).parent / other['seedFile']
                    require(other_key.is_file() and ',' not in str(other_key), 'invalid extra seat key path')
                    args.append(f"--palw-drill-extra-seat=key={other_key},bond={other['bondOutpoint']},"
                                f"fee={other['feeFloatOutpoint']},pay={other['address']}")
            if index == producer:
                args.append('--palw-produce')
            clock.start_peer(f'peer-{index}', node, args,
                             heartbeat_permit=permit_path if index == 0 else None)
        clock.seal()

        def connect(peer):
            clock._alive()
            try:
                return WsRpc(host='127.0.0.1', port=peer['json'], timeout=5)
            except OSError:
                return None

        clients = []
        startup_deadline = time.monotonic() + startup_timeout
        for peer in peers:
            client = wait_until(startup_deadline, lambda: connect(peer))
            stack.callback(client.close)
            # The handshake timeout is only for startup probes. A retained block can need
            # a full native validation step when the databases have just reopened.
            client.sock.settimeout(step_timeout)
            clients.append(client)
            chain_identity(client, expected)
        def capture_failure(kind, error, traceback):
            if error is None or not isinstance(error, Exception) or isolated_node is None:
                return
            # These sockets are owned by this run and close immediately after the audit.
            # A failed peer must not prevent evidence collection from its two neighbours.
            claim = None
            peers_at_failure = []
            try:
                original = output / 'studio/original.json'
                if not original.exists() and checkpoint is not None:
                    original = checkpoint / 'studio/original.json'
                if original.exists():
                    claim = json.loads(original.read_bytes())['expected']['claim']
                for i, rpc in enumerate(clients):
                    row = dict(peer=i)
                    try:
                        rpc.sock.settimeout(3)
                        before, stamp = chain_identity(rpc, expected)
                        row.update(selectedParent=before['sink'], daa=before['virtualDaaScore'])
                        vesting = rpc.call('getPalwRewardVesting', dict(
                            bond='', payoutAddress='', claimId=claim or '', limit=1, after='', execAfter=''))
                        if claim:
                            kernel = rpc.call('getPalwKernelClaim', dict(claimId=claim))
                            if kernel.get('diagnosticJson'):
                                row['diagnostic'] = json.loads(kernel['diagnosticJson'])
                        if vesting['available'] and chain_identity(rpc, expected)[1] == stamp:
                            row['stateRoot'] = hash64(vesting['stateRoot'])
                            row['appliedDaa'] = unsigned(vesting['native']['tipDaa'])
                    except Exception as diagnostic_error:
                        row['readError'] = str(diagnostic_error)
                    peers_at_failure.append(row)
                write_new(output / 'failure-context.json', dict(
                    exception=kind.__name__, cause=str(error), claim=claim, peers=peers_at_failure,
                    retry='reconcile the last signed carrier and selected state before restarting'))
            except (ValueError, KeyError, OSError) as capture_error:
                print(f'failure context unavailable: {capture_error}', flush=True)

        stack.push(capture_failure)
        for client in clients[1:]:
            client.call('addPeer', {'peerAddress': {'ip': '127.0.0.1', 'port': peers[0]['p2p']}, 'isPermanent': True})

        wait_until(time.monotonic() + step_timeout, lambda:
                   True if all(rpc.call('getConnectedPeerInfo')['peerInfo'] for rpc in clients) else None)

        next_retained_retry = 0.0

        def agreement():
            nonlocal next_retained_retry
            clock._alive()
            try:
                views = [chain_identity(rpc, expected)[0] for rpc in clients]
            except ContextMoved:
                return None
            if len({(view['sink'], view['virtualDaaScore']) for view in views}) == 1:
                if any(view['tipHashes'] != [view['sink']] for view in views):
                    if time.monotonic() < next_retained_retry:
                        return None
                    if retry_shared_child(clients, views):
                        next_retained_retry = time.monotonic() + 2
                        return None
                return views[0]
            if time.monotonic() >= next_retained_retry:
                retry_retained_sink(clients, views, relay_missing=True)
                next_retained_retry = time.monotonic() + 2
            return None

        steps = 0
        pending_control = None

        def step():
            nonlocal steps, pending_control
            require(steps < maximum_steps, 'isolated clock step limit reached')
            before = wait_until(time.monotonic() + step_timeout, agreement)
            if permit_path is not None:
                if pending_control is not None:
                    txid, slot = pending_control
                    require(before['virtualDaaScore'] == slot, 'reserved DAA moved before heartbeat permit')
                else:
                    txid = None
                with tempfile.NamedTemporaryFile(mode='w', dir=clock.directory, delete=False) as stream:
                    temporary = Path(stream.name)
                    json.dump(dict(sink=before['sink'], daa=before['virtualDaaScore'], transactionId=txid), stream)
                os.replace(temporary, permit_path)
            request_slot = permit_path is not None and pending_control is None
            with requested_heartbeat_slot(clock, before, request_slot):
                acknowledgement = clock.advance_to(clock.current + HEARTBEAT_INTERVAL_MS)
                steps += 1
                after = before
                deadline = time.monotonic() + settle_seconds
                while time.monotonic() < deadline:
                    candidate = agreement()
                    if candidate is not None:
                        after = candidate
                        if after['sink'] != before['sink']:
                            break
                        if request_slot and 'slotAcknowledgement' not in acknowledgement:
                            slot = acknowledge_requested_slot(clock, before)
                            if slot is not None:
                                acknowledgement['slotAcknowledgement'] = slot
                    time.sleep(0.1)
            write_new(output / f'clock-{steps:06}.json', dict(acknowledgement, before=before, after=after))
            if permit_path is not None and pending_control is not None and before['sink'] != after['sink']:
                txid, slot = pending_control
                source = block_read(clients[0], after['sink'], transactions=True)
                require(source['header']['daaScore'] == slot and any(
                    tx.get('verboseData', {}).get('transactionId') == txid for tx in source['transactions']),
                    'the selected source did not carry the signed tokenizer control at its slot')
                write_new(output / f'tkr-source-{slot}.json', dict(
                    txid=txid, reservedDaa=slot, sourceBlock=after['sink']))
                pending_control = None
            return after

        # Registration supplies the normal signed carriers. The owned clock
        # advances only between reads, so it cannot race a control send.
        view = wait_until(time.monotonic() + step_timeout, agreement)
        registration_budget = sum(unsigned(registration[field]) for field in (
            'maximumCarrierBatchFeeSompi', 'maximumInventoryPrepaidSompi',
            'maximumTkrFeeSompi', 'maximumRegistrationChargeSompi'))
        recipients = [('registration', registrant, registration_bond, registration_budget)]
        if producer is not None:
            studio_bond = bootstrap['seats'][peers[producer]['seat']]['bond']
            recipients.append(('studio', producer, studio_bond, 0))
        if fund_from_genesis and checkpoint is None:
            fund_private_carriers(output, registration, bootstrap, expected, peers, clients, recipients, step)
            view = wait_until(time.monotonic() + step_timeout, agreement)
        if resume_warmup and fund_from_genesis:
            resume_pending_funding(resume_warmup, output, registration, bootstrap, expected, peers, clients, recipients, step)
        if resume_claim is None:
            funding = {label: require_independent_funding(clients[owner], bond, minimum, require_reservation=False)
                       for label, owner, bond, minimum in recipients if resume_studio is None or label == 'studio'}
            write_new(output / 'carrier-funding.json', funding)
            if prepare_funding:
                return dict(status='registration-carriers-funded', sink=view['sink'], daa=view['virtualDaaScore'],
                            signers=list(funding), registrationSubmitted=False)
            while view['virtualDaaScore'] < activation:
                view = step()
            if resume_studio is None:
                require_independent_funding(clients[registrant], registration_bond, registration_budget)
            if producer is not None:
                require_independent_funding(clients[producer], studio_bond, 0)
        if resume_studio is not None or resume_claim is not None:
            require(after_registration is not None, 'Studio resume requires its lifecycle callback')
            result = json.loads((checkpoint / 'registration-result.json').read_text())
            prior = result['registration']
            row = prior['registration']
            require(result['expected'] == dict(version=1, **expected) and result['nativeTokenizerRegistered'] is True
                    and row['status'] == 'complete', 'checkpoint belongs to another chain or registration')
            if resume_claim is not None:
                # Finished registration sessions can retire before the claim's notice deadline.
                # Its terminal point and the exact later admission must still be on each peer's chain.
                terminal = row['terminal']
                for client in clients:
                    block = block_read(client, hash64(terminal['block']))
                    require(block['verboseData']['isChainBlock'] is True and block['header']['daaScore'] == terminal['daa'],
                            'checkpoint registration Finish is no longer selected')
        else:
            def relay_control(txid, slot):
                """Place the exact signed control at the heartbeat miner."""
                nonlocal pending_control
                if permit_path is not None and slot is not None:
                    require(pending_control is None, 'another tokenizer control awaits its source block')
                    pending_control = (txid, slot)
                source, miner = clients[registrant], clients[0]
                if source is miner:
                    return
                def check_context():
                    tip = agreement()
                    if tip is None:
                        return False
                    if slot is not None:
                        require(tip['virtualDaaScore'] == slot, 'tokenizer slot moved before relay')
                    return True

                relay_registered_control(source, miner, txid, step_timeout, check_context)

            def relay_carrier(txid):
                # A fence reconnect can interrupt the registrant's first transaction announcement.
                # Once the transaction has left its mempool the native acceptance reader takes over.
                try:
                    clients[registrant].call('getMempoolEntry', dict(transactionId=txid, includeOrphanPool=True,
                                                                  filterTransactionPool=False))
                except RuntimeError as error:
                    if 'not found' in str(error):
                        return
                    raise
                relay_control(txid, None)

            workflow = RegistrationWorkflow(registration, output / 'registration', clients[registrant], progress=step,
                                            relay_carrier=relay_carrier if isolated_node else None)
            if isolated_node and registration.get('genesisClassId'):
                # Prepared controls already carry the opener signature. Fund their exact-slot
                # carriers with the separate test treasury, which never runs a Panel service.
                fee_key = Path(registration['bootstrap']).parent / bootstrap['main']['seedFile']
                require(fee_key.is_file(), 'isolated tokenizer fee payer unavailable')
                workflow.tokenizer_fee_key = ['--key-file', str(fee_key)]
            if resume_active_tokenizer is not None:
                result = continue_active_tokenizer(resume_active_tokenizer, workflow, clients, expected, relay_control)
            else:
                result = workflow.execute(resume_inventory / 'registration' if resume_inventory else None,
                                          tkr_checkpoint=resume_tokenizer / 'registration' if resume_tokenizer else None,
                                          relay_control=relay_control)
        if resume_claim is None:
            readback = wait_until(time.monotonic() + step_timeout,
                                  partial(completed_registration_on_peers, clients, expected, result['registration']))
            write_new(output / 'tokenizer-registration-three-peer-readback.json', readback)
        write_new(output / 'registration-result.json', result)
        if after_registration is not None:
            # The next stage must use these very peers and this clock owner.
            result = after_registration(result, clients, step, clock.directory, executor_bond)
        write_new(output / 'result.json', result)
        return result


def retain_studio_claim(rpc, rail, claim, outbox):
    """Make the Studio executor's own carrier material available to its local responder."""
    claim = hash64(claim)
    facts = rpc.call('getPalwProducerFacts', dict(classId='', bondTransactionId='', bondIndex=0, withBond=False))
    target = Path(facts['palwRetentionDir'])
    require(target.is_absolute() and target.is_dir(), 'executor retention directory is unavailable')
    root = (outbox / 'retention').resolve()
    require(root.is_relative_to(outbox.resolve()), 'retention source escapes the Studio outbox')
    copied = {}
    for key, suffix in [('material_file', '.material'), ('answer_file', '.answer')]:
        name = claim + suffix
        source = Path(rail[key])
        require(source.resolve() == root / name and source.is_file(), 'unexpected Studio retention file')
        destination = target / name
        digest = sha256_file(source)
        # Publish only complete files, including when outbox and peer DB are on different volumes.
        if not destination.exists():
            with tempfile.NamedTemporaryFile(dir=target) as scratch:
                with source.open('rb') as stream:
                    shutil.copyfileobj(stream, scratch)
                scratch.flush()
                try:
                    os.link(scratch.name, destination)
                except FileExistsError:
                    pass
        require(not destination.is_symlink(), 'executor retention file is a symlink')
        require(sha256_file(destination) == digest, 'executor retention bytes differ')
        copied[name] = digest
    return dict(claim=claim, files=copied)


def studio_admission(rpc, expected, scan_from, data):
    """Keep a selected carrier and a refused native claim distinguishable after submission."""
    dag, before = chain_identity(rpc, expected)
    response = read_claim_detail(rpc, expected['claim'])
    require(response['available'] is True, 'native claim details unavailable')
    if response['found']:
        return observe(rpc, expected, maximum_chain_blocks=PROTECTED_LIFECYCLE_SCAN_BLOCKS)
    try:
        carrier = observe_transaction(rpc, dict(expected, scanFromBlock=scan_from or dag['pruningPointHash']),
                                      maximum_chain_blocks=PROTECTED_LIFECYCLE_SCAN_BLOCKS)
    except AcceptancePending:
        return None
    if list(before) != carrier['context']:
        raise ContextMoved('claim lookup and carrier acceptance came from different snapshots')
    write_new(data / 'carrier-accepted-without-claim.json', dict(carrier=carrier, claimDetail=response))
    raise ValueError(f"Studio carrier accepted in {carrier['acceptingBlock']} but claim {expected['claim']} is absent")


def receipt_window_elapsed(original, detail):
    accepted_daa = unsigned(original['origin']['acceptedDaa'])
    deadline = accepted_daa + PROTECTED_HARD_WINDOW_DAA
    if detail.get('receiptDraw'):
        deadline = min(deadline, unsigned(detail['receiptDraw']['lastEligibleDaa']))
    return unsigned(detail['tipDaa']) > deadline


def expired_unspent_receipt(clients, expected, original):
    """Record an expired right only if every peer still sees the same certified, unspent claim."""
    rows, stamps = [], []
    for client in clients:
        dag, stamp = chain_identity(client, expected)
        detail = observe_claim_progress(client, expected, original)
        if chain_identity(client, expected)[1] != stamp:
            raise ContextMoved('peer moved during the unspent receipt read')
        if not receipt_window_elapsed(original, detail):
            return None
        quanta = detail['receiptQuanta']
        if unsigned(quanta['spentCount']) != 0:
            raise ContextMoved('a peer observed a consumed receipt')
        require(detail['claim']['phase'] == 'final' and require_gate_c_status(detail)
                and detail['claim']['quantaSpent'] == 0 and quanta['spentIndicesComplete'] is True
                and quanta['spentIndices'] == [], 'incomplete certified unspent receipt view')
        rows.append(dict(sink=dag['sink'], tipDaa=detail['tipDaa'], quanta=quanta, draw=detail.get('receiptDraw')))
        stamps.append(stamp)
    if any(row != rows[0] for row in rows):
        raise ContextMoved('peers differ at the receipt deadline')
    for client, stamp in zip(clients, stamps):
        if chain_identity(client, expected)[1] != stamp:
            raise ContextMoved('a peer moved during the final deadline check')
    return rows


def receipt_peer_view(rpc, expected, producer, receipt, quantum):
    """Read the same selected receipt and spent quantum from a separate node."""
    dag, stamp = chain_identity(rpc, expected)
    producer_sink, _, producer_daa, *_ = producer['context']
    if (dag['sink'], dag['virtualDaaScore']) != (producer_sink, producer_daa):
        raise ContextMoved('waiting for receipt peer to reach the producer sink')
    approval = producer['panelApprovalAcceptance']
    observed = observe(rpc, expected, previous=producer, receipt=receipt,
                       panel_approval=approval['carrierTransaction'],
                       maximum_chain_blocks=PROTECTED_LIFECYCLE_SCAN_BLOCKS)
    if list(stamp) != observed['context']:
        raise ContextMoved('receipt peer moved during validation')
    claim = observed['detail']['claim']
    quanta = observed['detail']['receiptQuanta']
    spent = quanta['spentIndices']
    require(claim['phase'] == 'final' and observed['panelApprovalAcceptance'] == approval,
            'receipt peer did not confirm the same Final and Panel approval')
    require(require_gate_c_status(observed['detail']), 'receipt peer did not confirm Gate C certification')
    require(observed['receiptBlock']['header'] == producer['receiptBlock']['header'],
            'receipt peers returned different block headers')
    require(quanta == producer['detail']['receiptQuanta'] and quanta['spentIndicesComplete'] is True
            and quanta['spentCount'] == claim['quantaSpent'] == len(set(spent)) == len(spent)
            and quantum in spent, 'receipt peer did not confirm the same unique consumed quantum')
    return observed


def read_committed_queue_row(port, queue_id, deadline):
    require(unsigned(port, 16) > 0, 'Studio needs an explicit loopback port')
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    url = f'http://127.0.0.1:{port}/api/v1/network/mining-queue'

    def selected_row():
        try:
            with http.open(url, timeout=5) as response:
                matches = [row for row in json.load(response)['jobs'] if row['id'] == queue_id]
        except urllib.error.URLError as error:
            if isinstance(error.reason, (ConnectionError, TimeoutError)):
                return None
            raise
        require(len(matches) <= 1, 'duplicate Studio queue ID')
        if not matches:
            return None
        row = matches[0]
        if row['status'] in ('queued', 'running'):
            return None
        require(row['status'] == 'committed', f"Studio job {queue_id} ended with {row['status']}: {row.get('error')}")
        return row

    return wait_until(deadline, selected_row)


def read_studio_main_job(port, main_job, deadline):
    """Join the queue row chosen in Studio and the rail's on-disk submission for that row."""
    require(len(main_job) in (2, 3), 'expected QUEUE_ID OUTBOX [SCAN_FROM_BLOCK]')
    queue_id, directory = main_job[:2]
    scan_from = hash64(main_job[2]) if len(main_job) == 3 else None
    outbox = Path(directory)
    require(outbox.is_absolute() and outbox.is_dir(), 'Studio gateway outbox is unavailable')
    queue = read_committed_queue_row(port, queue_id, deadline)
    stem = outbox / ('fp-job-' + hash64(queue['fp_job_id'])[:16])
    summary = stem.with_suffix('.rail.json')

    def signed_rail():
        if summary.is_file():
            # The rail can still be writing its JSON when the directory entry becomes visible.
            try:
                return json.loads(summary.read_text())
            except json.JSONDecodeError:
                return None
        require(not stem.with_suffix('.json.submit-failed').is_file(), f'rail stopped submitting Studio job {queue_id}')
        require(not stem.with_suffix('.commitment-unsigned.borsh.expired').is_file(), f'Studio job {queue_id} expired')
        return None

    return dict(studioRun=queue, outbox=str(outbox), rail=wait_until(deadline, signed_rail), scanFromBlock=scan_from)


def follow_studio_queue_submission(config, output, registration, clients, step, logs, executor_bond, submission=None, *, main_job=None):
    """Join a Studio main queue job submitted by its gateway and protected rail."""
    timeout = unsigned(config['studio']['timeoutSeconds'])
    deadline = time.monotonic() + timeout
    if main_job is not None:
        bundle = read_studio_main_job(config['studio']['port'], main_job, deadline)
    else:
        bundle = wait_until(deadline, lambda: json.loads(submission.read_text()) if submission.is_file() else None)
    queue = bundle['studioRun']
    job_id = hash64(queue['fp_job_id'])
    outbox = Path(bundle['outbox'])
    require(outbox.is_absolute() and outbox.is_dir(), 'Studio gateway outbox is unavailable')
    job = json.loads((outbox / f'fp-job-{job_id[:16]}.json').read_text())
    require(job.get('schema') == 'misaka.palw.fp-v3-gateway-artifact.v1'
            and job.get('executor_bond') == executor_bond == (job.get('receipt') or {}).get('executor_bond'),
            'gateway job does not name the owned Studio executor')
    rail = bundle['rail']
    chain = registration['chain']
    expected = expectation_from_studio(queue, job, rail, chain)
    scan_from = bundle['scanFromBlock'] if main_job is not None else hash64(bundle['scanFromBlock'])
    rpc = clients[unsigned(config['studio']['producerPeer'])]
    data = output / 'studio'
    data.mkdir(mode=0o700)
    write_new(data / 'studio-run.json', queue)
    write_new(data / 'studio-evidence.json', dict(studioRun=queue, studioJob=job, rail=rail, chain=chain))
    write_new(data / 'executor-retention.json', retain_studio_claim(rpc, rail, expected['claim'], outbox))
    until = partial(until_claim_observation, step=step, timeout=timeout, deadline=deadline, check_alive=None)
    original = until('Studio queue claim admission', partial(studio_admission, rpc, expected, scan_from, data))
    write_new(data / 'original.json', original)
    return observe_admitted_studio(config, registration, clients, until, [logs], data, original, executor_bond)


def studio_lifecycle(config, output, registration, clients, step, logs, executor_bond):
    """Run one fresh Studio request and retain native observations as it lands."""
    studio = config['studio']
    port = unsigned(studio['port'], 16)
    require(port > 0, 'Studio needs an explicit loopback port')
    executable, settings = Path(studio['executable']), Path(studio['settings'])
    models, validator = Path(studio['models']), Path(studio['receiptValidator'])
    for path in (executable, settings, models, validator):
        require(path.is_absolute() and path.exists(), 'Studio paths must be absolute and present')
    settings_value = json.loads(settings.read_text())
    node = settings_value['node']
    fp = node['free_prompt']
    reg = config['registration']
    require(fp['evidence_provider'] == f"http://127.0.0.1:{config['provider']['port']}"
            and fp['private_protected']['genesis_salt'] == reg['salt'],
            'Studio settings differ from the owned chain or evidence provider')
    data = output / 'studio'
    data.mkdir(mode=0o700)
    # The producer's own RPC exposes its reserved Panel UTXOs to the rail.
    producer = unsigned(studio['producerPeer'])
    peer = config['peers'][producer]
    rpc = clients[producer]
    node['misaka_rpc'] = f"ws://127.0.0.1:{peer['borsh']}"
    fp['rpc_json'] = f"ws://127.0.0.1:{peer['json']}"
    settings = data / 'settings.json'
    write_new(settings, settings_value)
    timeout = unsigned(studio['timeoutSeconds'])
    deadline = time.monotonic() + timeout
    base = f'http://127.0.0.1:{port}/api/v1'
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(path, payload=None):
        body = None if payload is None else json.dumps(payload).encode()
        req = urllib.request.Request(base + path, data=body,
                                     headers={'Content-Type': 'application/json'})
        try:
            with http.open(req, timeout=min(600, max(1, deadline - time.monotonic()))) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            message = error.read(4096).decode('utf-8', errors='replace')
            write_new(data / 'http-error.json', dict(path=path, status=error.code, body=message))
            raise ValueError(f'Studio {path} returned HTTP {error.code}: {message}') from error

    with (data / 'studio.log').open('xb') as log:
        child = subprocess.Popen(
            [str(executable), '--host', '127.0.0.1', '--port', str(port),
             '--settings', str(settings), '--models-dir', str(models), '--data-dir', str(data)],
            stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
            env={k: v for k, v in os.environ.items() if not k.startswith('MISAKA_STUDIO_')},
        )
        started = False
        try:
            def ready():
                require(child.poll() is None, 'Studio exited before serving its API')
                try:
                    return request('/network/prompt-stack')
                except urllib.error.URLError:
                    return None

            wait_until(deadline, ready)
            discovered = request('/models/refresh', {})
            artifact = Path(fp['artifact']).resolve()
            selected = [model for model in discovered if Path(model['path']).resolve() == artifact]
            require(len(selected) == 1, 'Studio did not discover the exact configured model')
            write_new(data / 'studio-model.json', selected[0])
            stack = request('/network/prompt-stack/start', {})
            started = True
            write_new(data / 'stack.json', stack)
            outbox = Path(stack['outbox'])
            require(outbox.is_absolute() and outbox.is_relative_to(data), 'Studio outbox is outside this run')
            prompt = {'prompt': studio['prompt'], 'max_tokens': unsigned(studio['maxTokens'], 32)}
            write_new(data / 'request.json', prompt)
            def gateway_ready():
                status = request('/network/prompt-mining')
                if status.get('health'):
                    return status
                current = request('/network/prompt-stack')
                if not current['gateway']['running']:
                    write_new(data / 'gateway-startup-failed.json', current)
                    raise ValueError('Studio gateway exited before its health endpoint became ready')

            gateway = wait_until(min(deadline, time.monotonic() + config['startupTimeoutSeconds']), gateway_ready)
            write_new(data / 'gateway-health.json', gateway)
            scan_from = chain_identity(rpc, registration['chain'])[0]['sink']
            run_result = request('/network/prompt-mining/run', prompt)
            write_new(data / 'studio-run.json', run_result)
            job_id = hash64(run_result['fp_job_id'])
            stem = outbox / ('fp-job-' + job_id[:16])
            rail_path = stem.with_suffix('.rail.json')
            failed_summary = stem.with_suffix('.json.submit-failed')
            expired_commitment = stem.with_suffix('.commitment-unsigned.borsh.expired')

            def check_studio(stage):
                require(child.poll() is None, 'Studio exited during ' + stage)

            until = partial(until_claim_observation, step=step, timeout=timeout, deadline=deadline, check_alive=check_studio)

            def submission():
                require(child.poll() is None, 'Studio exited during protected rail submission')
                # The rail removes terminal failures from the status endpoint's
                # input queue. Keep the local marker as the authoritative reason
                # to stop stepping this job.
                require(not failed_summary.exists(), f'rail stopped submitting Studio job {job_id}')
                require(not expired_commitment.exists(), f'Studio job {job_id} expired before submission')
                job = request('/network/prompt-mining/jobs/' + job_id)
                require(job.get('status') not in ('answered', 'misattributed', 'voided'),
                        f"Studio job {job_id} cannot produce a claim: {job.get('note')}")
                if not job.get('submission_txid') or not rail_path.is_file():
                    return None
                rail = json.loads(rail_path.read_text())
                expected = expectation_from_studio(run_result, job, rail, registration['chain'])
                retained = retain_studio_claim(rpc, rail, expected['claim'], outbox)
                write_new(data / 'executor-retention.json', retained)
                write_new(data / 'studio-evidence.json',
                          dict(studioRun=run_result, studioJob=job, rail=rail, chain=registration['chain']))
                return expected

            # Publication and signing use the quoted parent. Open the next
            # heartbeat slot only after Studio reports its signed carrier.
            expected = wait_until(deadline, submission)

            original = until('protected original admission', partial(studio_admission, rpc, expected, scan_from, data))
            write_new(data / 'original.json', original)
            return observe_admitted_studio(config, registration, clients, until, [logs], data, original, executor_bond)
        finally:
            if started and child.poll() is None:
                try:
                    write_new(data / 'stack-final.json', request('/network/prompt-stack'))
                    request('/network/prompt-stack/stop', {})
                except (OSError, ValueError):
                    pass
            stop_child(child)


def until_claim_observation(stage, read, *, step, timeout, deadline, check_alive, admitted=False):
    stage_deadline = time.monotonic() + timeout if admitted else deadline
    host_busy_since = None
    highest_daa = None
    retry_moved_snapshot = True
    while time.monotonic() < stage_deadline:
        if check_alive is not None:
            check_alive(stage)
        try:
            value = read()
            host_busy_since = None
        except HostClaimReadBusy:
            # Older nodes report actual competing leases but omit the host limit. Give those
            # leases a bounded chance to drain while retaining the original refusal on timeout.
            if host_busy_since is None:
                host_busy_since = time.monotonic()
            if time.monotonic() - host_busy_since >= min(timeout, 120):
                raise
            time.sleep(0.5)
            continue
        except ClaimReadBusy:
            # Retry this observation on the same clock slot after native leases can drain.
            time.sleep(0.25)
            continue
        except ContextMoved:
            # Allow an in-flight block or earlier context sample to
            # settle before opening another heartbeat slot.
            if retry_moved_snapshot:
                retry_moved_snapshot = False
                time.sleep(0.1)
                continue
            value = None
        if value is not None:
            return value
        daa = step()['virtualDaaScore']
        retry_moved_snapshot = True
        if admitted and (highest_daa is None or daa > highest_daa):
            highest_daa = daa
            stage_deadline = time.monotonic() + timeout
    raise TimeoutError(stage)


def receipt_delivery(log_dirs, producer, receipt, peer_count):
    """Read the first native acceptance for this hash on each peer, oldest run first."""
    prefix = f'Accepted block {hash64(receipt)} via '
    rows = []
    for peer in range(peer_count):
        expected = 'submit block' if peer == producer else 'relay'
        for directory in reversed(log_dirs):
            path = directory / f'peer-{peer}.log'
            try:
                stream = path.open(errors='replace')
            except FileNotFoundError:
                continue
            with stream:
                line = next((line.rstrip() for line in stream if prefix in line), None)
            if line is not None:
                route = line.split(prefix, 1)[1]
                require(route == expected, f'receipt {receipt} peer {peer} first accepted via {route}, expected {expected}')
                rows.append(dict(peer=peer, route=route, log=str(path), event=line))
                break
        else:
            raise ValueError(f'receipt {receipt} peer {peer} has no individual native acceptance event')
    return rows


def audit_protected_receipt(clients, producer, expected, original, approval, receipt, quantum, validator, record, log_dirs):
    rpc = clients[producer]
    observed = observe(rpc, expected, previous=original, receipt=receipt, panel_approval=approval,
                       maximum_chain_blocks=PROTECTED_LIFECYCLE_SCAN_BLOCKS)
    if not require_gate_c_status(observed['detail']):
        raise ContextMoved('Gate C certification changed before receipt readback')
    write_new(record, observed)
    audit = validate_receipt_observation(rpc, record, observed, expected, receipt, validator, quantum)
    peers = {str(index): receipt_peer_view(client, expected, observed, receipt, quantum)
             for index, client in enumerate(clients) if index != producer}
    # The receipt header commits to its parent. Read the applied state at the
    # common selected tip as well, while the observation stamps still match.
    first_delivery = receipt_delivery(log_dirs, producer, receipt, len(clients))
    roots = []
    for client in clients:
        vesting = client.call('getPalwRewardVesting', dict(bond='', payoutAddress='', claimId=expected['claim'],
                                                          limit=1, after='', execAfter=''))
        if not vesting['available'] or vesting['native']['tipDaa'] != observed['detail']['tipDaa']:
            raise ContextMoved('receipt post-state unavailable at the observed DAA')
        roots.append(hash64(vesting['stateRoot']))
    for index, client in enumerate(clients):
        _, stamp = chain_identity(client, expected)
        prior = observed if index == producer else peers[str(index)]
        if list(stamp) != prior['context']:
            raise ContextMoved('peer advanced during the final receipt audit')
    require(len(set(roots)) == 1, 'receipt post-state roots differ at the common selected tip')
    peer_record = record.with_suffix('.peers.json')
    write_new(peer_record, peers)
    return observed, dict(receiptAudit=audit, receiptObservation=record.name,
                          receiptValidationSha256=sha256_file(record.with_name(record.name + '.validation.json')),
                          receiptStateSink=observed['context'][0], receiptPeerStateRoots={str(i): root for i, root in enumerate(roots)},
                          receiptPeerObservations=peer_record.name, receiptFirstAcceptance=first_delivery,
                          receiptReadbackPeers=[producer, *(int(index) for index in peers)],
                          phase=observed['detail']['claim']['phase'],
                          securityCertification=observed['detail']['claim']['securityCertification'],
                          panelApproval=observed['panelApprovalAcceptance'])


def replacement_receipt_reader(config, log_dirs, data, clients):
    producer = unsigned(config['studio']['producerPeer'])
    rpc = clients[producer]
    validator = Path(config['studio']['receiptValidator'])
    log_paths = [directory / f'peer-{producer}.log' for directory in log_dirs]

    def read(previous, observed, quantum):
        expected = previous['expected']
        _, stamp = chain_identity(rpc, expected)
        try:
            detail = observe_claim_progress(rpc, expected, observed)
            if quantum not in detail['receiptQuanta']['spentIndices']:
                return None
            logs = [path for path in log_paths if path.is_file()]
            candidate = receipt_from_producer_log(logs, expected['claim'], rpc=rpc, spent_indices=[quantum])
            if chain_identity(rpc, expected)[1] != stamp:
                raise ContextMoved('selected branch changed while finding the replacement receipt')
            if candidate is None or candidate[0] == previous['receiptAudit']['block']:
                return None
            receipt, _ = candidate
            record = data / f'replacement-receipt-{uuid4().hex}.json'
            approval = previous['panelApproval']['carrierTransaction']
            replacement, fields = audit_protected_receipt(
                clients, producer, expected, observed, approval, receipt, quantum, validator, record, log_dirs)
        except ValueError:
            if chain_identity(rpc, expected)[1] != stamp:
                raise ContextMoved('selected branch moved during replacement receipt readback')
            raise
        if list(stamp) != replacement['context']:
            raise ContextMoved('replacement receipt audit changed branch generation')
        return dict(previous, **fields), replacement

    return read


def independent_replay_record(logs, claim, executor):
    """Find a separate peer's completed comparison of this exact protected job."""
    import re
    pattern = re.compile(r'claim ' + hash64(claim) + r': public bond PalwBondKeyV2\(TransactionOutpoint \{ transaction_id: '
                         r'([0-9a-f]{128}), index: (\d+) \}\) reproduced the protected prompt, execution, output, stop and tokenizer;')
    for path in logs:
        with path.open() as stream:
            for line in stream:
                match = pattern.search(line)
                if match:
                    bond = f'{match[1]}:{match[2]}'
                    if bond != executor:
                        return dict(peer=path.stem, bond=bond, claim=claim, record=line.strip())
    return None


def base_attempt_has_block_room(rpc, parent):
    allocation = native_view(rpc, 'model-allocation')
    if allocation.get('tipBlock', parent) != parent:
        raise ContextMoved('allocation view names another selected parent')
    if 'baseAttemptHasBlockRoom' in allocation:
        return allocation['baseAttemptHasBlockRoom']

    # Older nodes expose model rows instead of the producer’s preflight decision.
    base = allocation.get('baseAttemptBudgetModel')
    row = next((r for r in allocation['models'] if r['model'] == base), None)
    if base and row is None and allocation['truncated']:
        single = native_view(rpc, 'model-allocation', base, optional=True)
        if single:
            if (single.get('tipBlock', parent) != parent or single['baseAttemptBudgetModel'] != base
                    or single['nowDaa'] != allocation['nowDaa']):
                raise ContextMoved('base model allocation changed during lookup')
            require(len(single['models']) == 1 and single['models'][0]['model'] == base,
                    'keyed allocation response differs from the requested base model')
            row = single['models'][0]
    room = row.get('availableBlockUnits') if row else None
    boundary = allocation.get('nextAllocationEpochDaa')
    if room is None or boundary is None or allocation['nowDaa'] >= boundary:
        return None
    return room >= allocation['blockUnitsPerBlock']


def native_attempt_opportunities(config, data, prefix, *, needs_admission=False, producer_rpc=None):
    """Give the ordinary producer a stable parent when the next step requires a new attempt."""
    salt = config.get('registration', {}).get('salt', '')
    enabled = any(salt.startswith(tag.hex()) for tag in
                  (b'MISAKA/TFO3/S2/', b'MISAKA/TFO3/G1/', b'MISAKA/TFO3/S3/', b'MISAKA/TFO3/G2/'))
    count, next_daa = 0, 0

    def offer(observing_rpc, parent, daa):
        nonlocal count, next_daa
        # Settlement can be observed on any peer. Quote and hold the parent
        # on the peer actually running --palw-produce.
        rpc = observing_rpc if producer_rpc is None else producer_rpc
        if count >= 6 or daa < next_daa:
            return
        allocation_stamp = {}
        if needs_admission:
            before = rpc.call('getBlockDagInfo')
            if before['sink'] != parent:
                raise ContextMoved('allocation quote moved off the offered attempt parent')
            has_room = base_attempt_has_block_room(rpc, parent)
            after = rpc.call('getBlockDagInfo')
            if after['sink'] != parent or after['virtualDaaScore'] != before['virtualDaaScore']:
                raise ContextMoved('allocation quote moved off the offered attempt parent')
            if has_room is False:
                return
            allocation_stamp = dict(virtualDaaScore=after['virtualDaaScore'], baseAttemptHasBlockRoom=has_room)
        count += 1
        next_daa = daa + 32
        began = time.monotonic()
        end = began + min(45, config['stepTimeoutSeconds'])
        while rpc.call('getBlockDagInfo')['sink'] == parent:
            remaining = end - time.monotonic()
            if remaining <= 0:
                break
            time.sleep(min(.25, remaining))
        write_new(data / f'{prefix}-{count}.json',
                  dict(parent=parent, daa=daa, elapsedSeconds=time.monotonic() - began, **allocation_stamp))
        if rpc.call('getBlockDagInfo')['sink'] != parent:
            raise ContextMoved('ordinary producer advanced the selected parent')

    return offer if enabled else None


def certification_attempt_state(rpc, sink, claim_id):
    lifecycle = native_view(rpc, 'claim-lifecycle', claim_id, optional=True)
    if lifecycle is None or lifecycle.get('tipBlock', sink) != sink:
        raise ContextMoved('Gate C lifecycle moved off the selected parent')
    require(lifecycle['claimId'] == claim_id and lifecycle['route'] == 'chain', 'Gate C lifecycle names another claim')
    if lifecycle['phase'] != 'final':
        raise ContextMoved('covering claim is no longer Final')
    cert = lifecycle.get('certification')
    if cert and cert['outcome'] in ('NotCertified', 'Vetoed', 'NoPopulation', 'Expired', 'Withdrawn', 'PublicCheckCertified'):
        return 'terminal-without-credit'
    if not cert or cert['drawn'] or cert['outcome'] is not None:
        return 'waiting'
    required = cert.get('requiredAnchorSpan')
    current = cert.get('currentAnchorSpan')
    if required is None or current is None or current < required:
        return 'needs-anchor'
    return 'waiting'


def settlement_attempt_due(rpc, sink, settlement, accepted, executor_bond):
    """A covering attempt can itself need an attempt block to bind or draw Gate C."""
    if not settlement['pendingAnchors'] and not settlement.get('uncertifiedFinalAnchors', 0):
        return True
    if not executor_bond:
        return False
    claims = rpc.call('getPalwClaims', dict(bond=executor_bond, role='executor', includeTerminal=True, limit=0))
    if not claims['available']:
        return False
    daa = settlement['sinkDaa']
    if claims['tipDaa'] != daa:
        raise ContextMoved('covering attempt list moved')
    due = False
    failed_finals = set()
    for claim in claims['claims']:
        if claim['isFreePrompt'] or claim['acceptedDaa'] < accepted:
            continue
        if claim['phase'] == 'provisional':
            reply = read_claim_detail(rpc, claim['claimId'])
            if not reply['available'] or not reply['found']:
                continue
            detail = json.loads(reply['viewJson'])
            if detail['tipBlock'] != sink or detail['tipDaa'] != daa:
                raise ContextMoved('covering Panel seed moved')
            seed = detail.get('g14PanelSeed')
            if seed is not None:
                due = seed['canSupplyPostCommitAnchor'] and not seed['hasPostCommitSeed']
        elif claim['phase'] == 'final' and settlement.get('uncertifiedFinalAnchors', 0):
            status = certification_attempt_state(rpc, sink, claim['claimId'])
            due = status == 'needs-anchor'
            if status == 'terminal-without-credit':
                failed_finals.add(claim['claimId'])
        if due:
            break
    if rpc.call('getBlockDagInfo')['sink'] != sink:
        raise ContextMoved('covering attempt evaluation moved')
    # A terminal Gate C refusal cannot be redrawn. Start a fresh covering
    # attempt only after accounting for every retained uncertified anchor.
    if due:
        return True
    return not settlement['pendingAnchors'] and 0 < len(failed_finals) == settlement.get('uncertifiedFinalAnchors', 0)


def observe_admitted_studio(config, registration, clients, until, log_dirs, data, original, executor_bond):
    expected = original['expected']
    producer = unsigned(config['studio']['producerPeer'])
    rpc = clients[producer]
    validator = Path(config['studio']['receiptValidator'])
    producer_logs = [directory / f'peer-{producer}.log' for directory in log_dirs]
    panel_logs = [directory / f'peer-{index}.log' for directory in log_dirs for index, peer in enumerate(config['peers'])
                  if index != producer and 'seat' in peer]
    observe_lifecycle = partial(observe, rpc, expected, maximum_chain_blocks=PROTECTED_LIFECYCLE_SCAN_BLOCKS)

    def pending_stage(stage, detail):
        if receipt_window_elapsed(original, detail) and unsigned(detail['receiptQuanta']['spentCount']) == 0:
            write_new(data / 'claim-window-elapsed.json', dict(
                stage=stage, expected=expected, origin=original['origin'], detail=detail))
            raise ValueError(f'protected claim hard deadline passed while waiting for {stage}')
        return None

    def progress_view():
        detail = observe_claim_progress(rpc, expected, original)
        row = detail['claim']
        require(row['phase'] != 'voided', f"Studio claim voided: {row.get('voidReason')}")
        require(detail['protectedOriginal']['publicRefutationRecorded'] is False,
                'public refutation recorded for Studio claim')
        return detail

    def panel_approved():
        detail = progress_view()
        if not detail['protectedOriginal']['fullReplayApprovalRecorded']:
            return pending_stage('Panel approval', detail)
        rows = detail.get('protectedReplayApprovals', [])
        logged = panel_approval_candidates(panel_logs, original['origin'])
        if any(row['bond'] != executor_bond and row['carrierTransaction'] in logged for row in rows):
            return observe_lifecycle(previous=original, panel_logs=panel_logs, excluded_panel_bond=executor_bond)
        # Multiple seat services can share a peer. Keep the on-chain selected non-executor
        # approval and additionally require a full independent comparison on another peer.
        witness = independent_replay_record(panel_logs, expected['claim'], executor_bond)
        if witness is None:
            return pending_stage('independent peer replay', detail)
        current = observe_lifecycle(previous=original, panel_logs=producer_logs, excluded_panel_bond=executor_bond)
        current['panelReplayPlacement'] = dict(approvalPeer=producer, executorPeer=producer, independentReplay=witness)
        return current

    approved = until('same-claim included Panel approval', panel_approved, admitted=True)
    write_new(data / 'panel-approval.json', approved)
    approval = approved['panelApprovalAcceptance']['carrierTransaction']

    def finalized():
        detail = progress_view()
        if detail['claim']['phase'] != 'final':
            return pending_stage('Final', detail)
        current = observe_lifecycle(previous=original, panel_approval=approval)
        if current['detail']['claim']['phase'] != 'final':
            raise ContextMoved('Final changed during full readback')
        return current

    final = until('same-claim Final with included Panel approval', finalized, admitted=True)
    write_new(data / 'final.json', final)

    certification_anchor = native_attempt_opportunities(config, data, 'certification-attempt', needs_admission=True)

    def certified():
        detail = progress_view()
        if not require_gate_c_status(detail):
            if certification_anchor and certification_attempt_state(rpc, detail['tipBlock'], expected['claim']) == 'needs-anchor':
                certification_anchor(rpc, detail['tipBlock'], detail['tipDaa'])
            return pending_stage('Gate C certification', detail)
        current = observe_lifecycle(previous=original, panel_approval=approval)
        if current['detail']['claim']['phase'] != 'final' or not require_gate_c_status(current['detail']):
            raise ContextMoved('Gate C certification changed during full readback')
        return current

    certification = until('same-claim Gate C certification', certified, admitted=True)
    write_new(data / 'gate-c-certification.json', certification)

    receipt_reads = 0
    offered_beacons = set()
    beacon_opportunity = native_attempt_opportunities(config, data, 'attempt-opportunity')

    def receipt_read():
        nonlocal receipt_reads
        current = progress_view()
        if current['receiptQuanta']['spentCount'] == 0:
            draw = current.get('receiptDraw')
            if draw is None and beacon_opportunity and current['tipDaa'] + 1 >= current.get('receiptDrawSlotDaa', 0):
                beacon_opportunity(rpc, current['tipBlock'], current['tipDaa'])
            if draw and draw['winningIndices'] and draw.get('spendBudgetFits') is False:
                blocked = data / 'winning-draw-budget-refusal.json'
                if not blocked.exists():
                    write_new(blocked, dict(reason='RECEIPT_BOND_BUDGET', claim=expected['claim'], draw=draw,
                                            stateRoot=draw['budgetRefusalStateRoot'], retry='candidate budget fits on selected parent'))
            if (draw and draw['winningIndices'] and draw['beaconBlock'] not in offered_beacons
                    and not draw.get('retirementReviewHeld', False)
                    and draw.get('spendBudgetFits', True) and current['tipDaa'] <= draw['lastEligibleDaa']):
                # Keep the native winner's parent available for template signing. Driving another
                # heartbeat immediately can stale a valid template while the producer is hashing it.
                beacon = hash64(draw['beaconBlock'])
                offered_beacons.add(beacon)
                write_new(data / f'winning-draw-{beacon}.json', dict(claim=expected['claim'], draw=draw))
                deadline = time.monotonic() + min(30, config['stepTimeoutSeconds'])
                while time.monotonic() < deadline:
                    if rpc.call('getBlockDagInfo')['sink'] != draw['selectedParent']:
                        raise ContextMoved('selected parent advanced during native receipt production')
                    time.sleep(.25)
            if draw and not receipt_window_elapsed(original, current) and draw['allLoseThroughDeadline']:
                views = []
                for client in clients:
                    detail = observe_claim_progress(client, expected, original)
                    if detail['tipBlock'] != draw['selectedParent'] or detail.get('receiptDraw') != draw:
                        raise ContextMoved('ticket loss readback moved across peers')
                    require(detail['receiptQuanta']['spentCount'] == 0 and require_gate_c_status(detail),
                            'ticket loss readback is not certified and unspent')
                    views.append(dict(sink=detail['tipBlock'], draw=draw))
                result = dict(status='ticket-lost', expected=expected, original=original['origin'],
                              phase='final', registration=registration, peers=views)
                write_new(data / 'ticket-loss.json', result)
                return result
            if receipt_window_elapsed(original, current):
                rows = expired_unspent_receipt(clients, expected, original)
                if rows is None:
                    return None
                result = dict(status='receipt-deadline-passed-unspent', expected=expected, original=original['origin'],
                              registration=registration, phase='final', securityCertification=current['claim']['securityCertification'],
                              panelApproval=approved['panelApprovalAcceptance'], unspentPeerViews=rows)
                write_new(data / 'receipt-window-elapsed.json', result)
                return result
            return None
        candidate = receipt_from_producer_log(
            producer_logs, expected['claim'], rpc=rpc,
            spent_indices=current['receiptQuanta']['spentIndices'])
        if candidate is None:
            if receipt_window_elapsed(original, current):
                write_new(data / 'receipt-readback-unresolved.json', dict(
                    expected=expected, origin=original['origin'], detail=current))
                raise ValueError('protected receipt spend is recorded but its selected block could not be matched')
            return None
        receipt, quantum = candidate
        receipt_reads += 1
        record = data / f'receipt-observation-{receipt_reads:04d}.json'
        observed, fields = audit_protected_receipt(clients, producer, expected, original, approval, receipt, quantum, validator, record, log_dirs)
        return dict(version=1, registration=registration, expected=expected, original=observed['origin'], **fields)

    result = until('same-claim receipt block and validated spent quantum', receipt_read, admitted=True)
    if result.get('status') in ('ticket-lost', 'receipt-deadline-passed-unspent'):
        return result
    write_receipt_checkpoint(data / 'receipt-checkpoint.json', result)
    offer = native_attempt_opportunities(config, data, 'settlement-attempt', needs_admission=True, producer_rpc=rpc)
    return follow_receipt_settlement(result, data, clients, until,
                                     executor_bond=executor_bond,
                                     offer_anchor=offer,
                                     replace_receipt=replacement_receipt_reader(config, log_dirs, data, clients))


def resume_admitted_studio(config, output, checkpoint, registration, clients, step, logs, executor_bond):
    source = checkpoint / 'studio'
    evidence = json.loads((source / 'studio-evidence.json').read_text())
    job = json.loads((source / 'studio-run.json').read_text())
    original = json.loads((source / 'original.json').read_text())
    require(job == evidence['studioRun'] and evidence['chain'] == registration['chain'],
            'checkpoint Studio job or chain changed')
    expected = expectation_from_studio(job, evidence['studioJob'], evidence['rail'], registration['chain'])
    require(expected == original['expected'], 'checkpoint Studio carrier differs from native admission')
    timeout = unsigned(config['studio']['timeoutSeconds'])
    until = partial(until_claim_observation, step=step, timeout=timeout, deadline=time.monotonic() + timeout, check_alive=None)
    for client in clients:
        until('same admission on resumed peer', partial(observe_claim_progress, client, expected, original), admitted=True)
    data = output / 'studio'
    data.mkdir(mode=0o700)
    for name, value in [('studio-run', job), ('studio-evidence', evidence), ('original', original)]:
        write_new(data / (name + '.json'), value)
    log_dirs = [logs]
    # warmup_checkpoint validated this lineage and its databases before starting peers.
    while (checkpoint / 'studio/original.json').is_file():
        log_dirs.append(checkpoint / 'clock')
        marker = checkpoint / 'warmup-resume.json'
        if not marker.is_file():
            break
        checkpoint = Path(json.loads(marker.read_text())['source'])
    return observe_admitted_studio(config, registration, clients, until, log_dirs, data, original, executor_bond)


def write_receipt_checkpoint(path, result, *, replace=False):
    # The receipt audit is immutable. The payout can move to a new accepting
    # block and is replaced only after all peers have observed the new output.
    scratch = tempfile.NamedTemporaryFile(mode='w', dir=path.parent, delete=False)
    name = Path(scratch.name)
    try:
        with scratch:
            json.dump(result, scratch, indent=2)
            scratch.write('\n')
            scratch.flush()
            os.fsync(scratch.fileno())
        if replace:
            os.replace(name, path)
        else:
            os.link(name, path)
    finally:
        name.unlink(missing_ok=True)
    directory = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def receipt_payout(rpc, receipt, *, dag=None, previously_seen=None):
    """Locate the source worker output on the selected chain of this private run."""
    block = block_read(rpc, receipt, transactions=True)
    require(block['header']['powAlgoId'] == 7, 'audited receipt is not a PFS3 block')
    if not block['verboseData']['isChainBlock']:
        return None
    page = chain_read(rpc, receipt, PROTECTED_LIFECYCLE_SCAN_BLOCKS, include_transactions=False)
    if not page['addedChainBlockHashes']:
        return None
    child = block_read(rpc, page['addedChainBlockHashes'][0], transactions=True)
    info = child['verboseData']
    if not info['isChainBlock'] or info['selectedParentHash'] != receipt:
        raise ContextMoved('selected child moved during receipt payout read')
    payload = bytes.fromhex(block['transactions'][0]['payload'])
    require(len(payload) >= 19 and len(payload) >= 19 + payload[18] and payload[18] > 0,
            'receipt coinbase has no complete worker script')
    script = payload[16:18][::-1].hex() + payload[19:19 + payload[18]].hex()
    coinbase = child['transactions'][0]
    # The private linear merge has one blue and no reds. Native validation of
    # the child checks every coinbase output against the selected parent's subsidy and fees.
    require(info['mergeSetBluesHashes'] == [receipt] and not info['mergeSetRedsHashes'],
            'ambiguous reward attribution outside the private linear merge')
    require(coinbase['outputs'] and coinbase['outputs'][0]['scriptPublicKey'] == script,
            'selected child did not pay the receipt worker as its first output')
    value = unsigned(coinbase['outputs'][0]['value'])
    require(value > 0, 'receipt worker reward is empty')
    txid = hash64(coinbase['verboseData']['transactionId'])
    outpoint = txid + ':0'
    child_hash = child['header']['hash']
    # The virtual UTXO can appear before a selected block has accepted the coinbase.
    accepted = chain_read(rpc, child_hash, PROTECTED_LIFECYCLE_SCAN_BLOCKS)
    if not accepted['addedChainBlockHashes']:
        return None
    accepting_hash = accepted['addedChainBlockHashes'][0]
    matches = [row for row in accepted['acceptedTransactionIds'] if row['acceptingBlockHash'] == accepting_hash]
    require(len(matches) == 1 and matches[0]['acceptedTransactionIds'].count(txid) == 1,
            'selected successor did not uniquely accept the worker coinbase')
    accepting = block_read(rpc, accepting_hash)
    if not accepting['verboseData']['isChainBlock'] or accepting['verboseData']['selectedParentHash'] != child_hash:
        raise ContextMoved('worker coinbase accepting block moved')
    utxos = rfc12_state_value(rpc, [outpoint])
    if dag and (utxos['virtualSelectedParent'], utxos['virtualDaaScore']) != (dag['sink'], dag['virtualDaaScore']):
        raise ContextMoved('worker UTXO came from another generation')
    entry = utxos['pointStates'][outpoint]
    observed_unspent = entry is not None
    if entry is None:
        if not previously_seen or (previously_seen['block'], previously_seen['child'], previously_seen['outpoint'],
                                   previously_seen.get('acceptingBlock')) != (receipt, child_hash, outpoint, accepting_hash):
            return None
        entry = previously_seen['output']
    require(unsigned(entry['blockDaaScore']) == unsigned(accepting['header']['daaScore']),
            'worker UTXO accepting DAA differs from selected acceptance')
    require(entry['isCoinbase'] and entry['amount'] == value and entry['scriptPublicKey'] == script,
            'worker UTXO differs from the accepted coinbase')
    return dict(block=receipt, receiptDaa=block['header']['daaScore'], child=child['header']['hash'],
                childDaa=child['header']['daaScore'], acceptingBlock=accepting_hash, outpoint=outpoint, output=entry,
                utxoObservation='unspent-at-read' if observed_unspent else 'previously-observed-at-same-acceptance',
                receiptSubsidy=int.from_bytes(payload[8:16], 'little'))


def settlement_at_acceptance(rpc, accepted):
    try:
        row = rpc.call('getPalwSettlement', dict(daaScore=accepted))
    except RuntimeError as error:
        if 'changed during the read' in str(error) or 'unavailable during pruning import' in str(error):
            raise ContextMoved('settlement generation changed') from error
        raise
    require(unsigned(row['daaScore']) == accepted, 'settlement read names another accepting DAA')
    return row


def offer_unsettled_parent(rpc, sink, row, accepted, executor_bond, offer_anchor):
    if (offer_anchor and row['available'] and not row['settled'] and row.get('dnsRetiredAt') is None
            and row['safeFrontierDaa'] < accepted and row['depth'] == 0
            and settlement_attempt_due(rpc, sink, row, accepted, executor_bond)):
        offer_anchor(rpc, sink, row['sinkDaa'])


def receipt_settlement_anchor(settlement, accepted):
    retired = settlement.get('dnsRetiredAt')
    depth = unsigned(settlement['depth'])
    if retired is not None:
        snapshot = settlement.get('nativeSettlement')
        require(isinstance(snapshot, dict) and snapshot.get('safe'), 'settled response lacks a native safe block')
        return (unsigned(retired), hash64(snapshot['safe']), depth)
    require(isinstance(settlement.get('securityCertificationPremise'), str) and settlement['securityCertificationPremise'].strip(),
            'protected settlement lacks the Gate C certification premise')
    frontier = unsigned(settlement['safeFrontierDaa'])
    require(frontier >= accepted, 'settled frontier precedes the worker UTXO')
    return (None, frontier, unsigned(settlement['safeFrontierBlueScore']), depth)


def receipt_settlement_view(clients, expected, receipt, *, seen_payouts=None, on_paid=None, confirm_spend=None, offer_anchor=None, executor_bond=None):
    """Read the worker UTXO and its own accepting DAA under one stable generation per peer."""
    payouts, rows, stamps = [], [], []
    for i, rpc in enumerate(clients):
        dag, stamp = chain_identity(rpc, expected)
        try:
            payout = receipt_payout(rpc, receipt, dag=dag, previously_seen=seen_payouts[i] if seen_payouts else None)
        except ValueError:
            if chain_identity(rpc, expected)[1] != stamp:
                raise ContextMoved('receipt chain changed during payout readback')
            raise
        if payout is None:
            return None
        if chain_identity(rpc, expected)[1] != stamp:
            raise ContextMoved('worker payout generation changed')
        payouts.append(payout)
        stamps.append(stamp)
    if any(s[0] != stamps[0][0] for s in stamps):
        raise ContextMoved('peers have different selected sinks')
    for index, payout in enumerate(payouts[1:], start=1):
        if payout != payouts[0]:
            if any(chain_identity(rpc, expected)[1] != stamp for rpc, stamp in zip(clients, stamps)):
                raise ContextMoved('a peer moved while comparing worker payouts')
            raise ValueError(f'worker payout differs at sink {stamps[0][0]}: peer 0 {payouts[0]!r}, peer {index} {payout!r}')
    if confirm_spend is not None and not confirm_spend():
        return None
    if on_paid is not None:
        if any(chain_identity(rpc, expected)[1] != stamp for rpc, stamp in zip(clients, stamps)):
            raise ContextMoved('a peer moved before the payout checkpoint')
        on_paid(payouts)
    accepted = unsigned(payouts[0]['output']['blockDaaScore'])
    for rpc, stamp, payout in zip(clients, stamps, payouts):
        sink = stamp[0]
        row = settlement_at_acceptance(rpc, accepted)
        sink_daa = block_read(rpc, sink)['header']['daaScore']
        if chain_identity(rpc, expected)[1] != stamp or row['sinkDaa'] != sink_daa:
            raise ContextMoved('settlement generation changed')
        if row['available'] is not True or row['settled'] is not True:
            # Past DNS retirement the native safe block governs. On the earlier profile a
            # later certified attempt must cover the paid UTXO. Rapidly changing every
            # template parent can prevent the ordinary producer from making that attempt.
            offer_unsettled_parent(rpc, sink, row, accepted, executor_bond, offer_anchor)
            return None
        rows.append(dict(sink=sink, payout=payout, settlement=row))
    for rpc, stamp in zip(clients, stamps):
        if chain_identity(rpc, expected)[1] != stamp:
            raise ContextMoved('a peer moved during settlement readback')

    require(len({receipt_settlement_anchor(row['settlement'], accepted) for row in rows}) == 1,
            'receipt peers disagree on the settlement anchor at the same sink')
    return rows


def follow_receipt_settlement(previous, data, clients, until, *, restarted=False, seen_payouts=None, replace_receipt=None, offer_anchor=None, executor_bond=None):
    expected, audit = previous['expected'], previous['receiptAudit']
    observed = json.loads((data / previous['receiptObservation']).read_text())
    receipt, quantum = hash64(audit['block']), unsigned(audit['quantumIndex'], 32)
    require(receipt == observed['receiptBlock']['header']['hash'] and observed['expected'] == expected
            and audit['claim'] == expected['claim'] and audit['nativeReceiptEnvelopeValidated'] is True,
            'completed receipt observation differs from the native audit')

    def consumed():
        details, stamps = [], []
        for client in clients:
            _, stamp = chain_identity(client, expected)
            if stamps and stamp[0] != stamps[0][0]:
                raise ContextMoved('receipt peers do not share a selected sink')
            if not block_read(client, receipt)['verboseData']['isChainBlock']:
                return None
            try:
                detail = observe_claim_progress(client, expected, observed)
            except ValueError:
                if chain_identity(client, expected)[1] != stamp:
                    raise ContextMoved('receipt branch moved during claim read')
                raise
            if chain_identity(client, expected)[1] != stamp:
                raise ContextMoved('receipt branch moved during claim read')
            quanta = detail['receiptQuanta']
            require(detail['claim']['phase'] == 'final' and require_gate_c_status(detail)
                    and quanta['spentIndicesComplete'] and quantum in quanta['spentIndices']
                    and quantum < unsigned(quanta['total'], 32)
                    and len(set(quanta['spentIndices'])) == quanta['spentCount'] == len(quanta['spentIndices'])
                    and detail['claim']['quantaSpent'] == quanta['spentCount'],
                    'peer lost the certified receipt spend')
            details.append(detail)
            stamps.append(stamp)
        if any(chain_identity(client, expected)[1] != stamp for client, stamp in zip(clients, stamps)):
            raise ContextMoved('a peer moved during receipt spend readback')
        return details

    seen = list(seen_payouts or [])
    require(not seen or len(seen) == len(clients), 'payout checkpoint peer count differs')

    def selected_spend():
        nonlocal previous, observed, receipt
        details = consumed()
        if details is not None or replace_receipt is None:
            return details
        replacement = replace_receipt(previous, observed, quantum)
        if replacement is None:
            return None
        new_previous, new_observed = replacement
        new_audit = new_previous['receiptAudit']
        new_receipt = hash64(new_audit['block'])
        require(new_receipt != receipt and new_receipt == new_observed['receiptBlock']['header']['hash']
                and new_previous['expected'] == expected == new_observed['expected']
                and new_previous['original'] == previous['original']
                and new_previous['registration'] == previous['registration']
                and new_audit['claim'] == expected['claim'] and new_audit['quantumIndex'] == quantum
                and new_audit['nativeReceiptEnvelopeValidated'] is True,
                'replacement receipt differs from the audited claim or quantum')
        write_receipt_checkpoint(data / 'receipt-checkpoint.json', new_previous, replace=True)
        previous, observed, receipt = new_previous, new_observed, new_receipt
        seen.clear()
        return consumed()

    details = until('certified same-claim spend before settlement', selected_spend, admitted=True)
    if restarted:
        write_new(data / 'restarted-claim.json', details)

    checked_acceptance = None

    def keep_payouts(payouts):
        nonlocal checked_acceptance
        checked_acceptance = payouts[0]
        if seen != payouts or not (data / 'receipt-payout.json').exists():
            write_receipt_checkpoint(data / 'receipt-payout.json', payouts, replace=True)
        seen[:] = payouts

    def settlement_read():
        nonlocal checked_acceptance
        if checked_acceptance and checked_acceptance.get('acceptingBlock'):
            # This process already verified this acceptance and spend on all peers. A
            # pending frontier only schedules the next read. Check the whole receipt
            # again on detachment, missing data or potential settlement.
            rpc = clients[0]
            accepted = unsigned(checked_acceptance['output']['blockDaaScore'])
            dag, stamp = chain_identity(rpc, expected)
            accepting = block_read(rpc, checked_acceptance['acceptingBlock'])
            if accepting['verboseData']['isChainBlock']:
                row = settlement_at_acceptance(rpc, accepted)
                if chain_identity(rpc, expected)[1] != stamp:
                    raise ContextMoved('paid acceptance moved during frontier check')
                if row['available'] and not row['settled']:
                    offer_unsettled_parent(rpc, dag['sink'], row, accepted, executor_bond, offer_anchor)
                    return None
            checked_acceptance = None
        if selected_spend() is None:
            return None
        return receipt_settlement_view(clients, expected, receipt, seen_payouts=seen,
                                       on_paid=keep_payouts, confirm_spend=consumed, offer_anchor=offer_anchor, executor_bond=executor_bond)

    rows = until('native settlement through worker payout', settlement_read, admitted=True)
    payouts = [row['payout'] for row in rows]
    settled = [dict(sink=row['sink'], settlement=row['settlement'], payout=row['payout']) for row in rows]
    write_new(data / 'receipt-settlement.json', settled)
    return dict(previous, status='receipt-settled', payout=payouts[0],
                settlement=dict(sink=rows[0]['sink'], settlement=rows[0]['settlement']), peers=len(rows))


def receipt_checkpoint(checkpoint):
    marker = checkpoint / 'studio/receipt-checkpoint.json'
    path = marker if marker.is_file() else checkpoint / 'result.json'
    require(path.is_file(), 'settlement requires a completed receipt audit')
    result = json.loads(path.read_text())
    require(isinstance(result.get('receiptAudit'), dict) and
            result['receiptAudit'].get('nativeReceiptEnvelopeValidated') is True,
            'settlement requires a completed receipt audit')
    return result


def copy_receipt_audit(prior, data, checkpoint):
    """Retain exact hashed bytes, including validation records omitted by older resumes."""
    name = checkpoint['receiptObservation']
    require(Path(name).name == name, 'invalid receipt observation filename')
    observation = (prior / name).read_bytes()
    observation_hash = hashlib.sha256(observation).hexdigest()
    report_name, validation_name = name + '.receipt.json', name + '.validation.json'
    expected_hash = checkpoint.get('receiptValidationSha256')
    files = {name: observation}

    def load(directory):
        report = (directory / report_name).read_bytes()
        validation = (directory / validation_name).read_bytes()
        digest = hashlib.sha256(validation).hexdigest()
        checks = json.loads(validation)
        require(checks['observationSha256'] == observation_hash
                and checks['receiptAuditSha256'] == hashlib.sha256(report).hexdigest()
                and checks['contextRechecked'] is True and json.loads(report) == checkpoint['receiptAudit']
                and (expected_hash is None or digest == expected_hash),
                'receipt validation evidence differs from the checkpoint')
        files.update({report_name: report, validation_name: validation})
        return digest

    if (prior / validation_name).exists() and (prior / report_name).exists():
        expected_hash = load(prior)
    else:
        require(expected_hash is None and not (prior / validation_name).exists() and not (prior / report_name).exists(),
                'incomplete receipt validation evidence')
        # Old resumes kept the observation and embedded report. Locate the
        # corresponding validator record among immutable runs of this home.
        if prior.parent.name.startswith('run-'):
            for directory in sorted(prior.parent.parent.glob('run-*/studio')):
                candidate = directory / validation_name
                if directory == prior or not candidate.is_file() or not (directory / report_name).is_file():
                    continue
                saved_observation = directory / name
                if saved_observation.is_file() and sha256_file(saved_observation) == observation_hash:
                    expected_hash = load(directory)
                    break
    for filename, payload in files.items():
        with (data / filename).open('xb') as stream:
            stream.write(payload)
            stream.flush()
            os.fsync(stream.fileno())
    return dict(checkpoint, receiptValidationSha256=expected_hash) if expected_hash else checkpoint


def resume_receipt_settlement(config, output, checkpoint, registration, clients, step, executor_bond=None):
    previous = receipt_checkpoint(checkpoint)
    prior = checkpoint / 'studio'
    evidence = json.loads((prior / 'studio-evidence.json').read_text())
    job = json.loads((prior / 'studio-run.json').read_text())
    expected = expectation_from_studio(job, evidence['studioJob'], evidence['rail'], registration['chain'])
    require(previous.get('expected') == expected and job == evidence['studioRun']
            and previous.get('registration') == registration and 'receiptAudit' in previous,
            'completed receipt belongs to another Studio job or chain')
    data = output / 'studio'
    data.mkdir(mode=0o700)
    previous = copy_receipt_audit(prior, data, previous)
    files = ['original.json', previous['receiptPeerObservations']]
    if 'receiptResubmissions' in previous:
        files.append(previous['receiptResubmissions'])
    for name in files:
        require(Path(name).name == name, 'invalid receipt checkpoint filename')
        write_new(data / name, json.loads((prior / name).read_text()))
    write_new(data / 'studio-run.json', job)
    write_new(data / 'studio-evidence.json', evidence)
    paid = prior / 'receipt-payout.json'
    seen = None
    if paid.is_file():
        seen = json.loads(paid.read_text())
        require(isinstance(seen, list) and len(seen) == len(clients) and all(isinstance(p, dict) for p in seen),
                'invalid saved peer payouts')
        write_receipt_checkpoint(data / 'receipt-payout.json', seen)
    write_receipt_checkpoint(data / 'receipt-checkpoint.json', previous)
    timeout = unsigned(config['studio']['timeoutSeconds'])
    until = partial(until_claim_observation, step=step, timeout=timeout, deadline=time.monotonic() + timeout, check_alive=None)
    producer = clients[unsigned(config['studio']['producerPeer'])]
    offer = native_attempt_opportunities(config, data, 'settlement-attempt', needs_admission=True, producer_rpc=producer)
    return follow_receipt_settlement(previous, data, clients, until, restarted=True, seen_payouts=seen,
                                     executor_bond=executor_bond,
                                     offer_anchor=offer,
                                     replace_receipt=replacement_receipt_reader(config, [output / 'clock', checkpoint / 'clock'], data, clients))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--config', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--resume-warmup', type=Path,
                        help='stopped run directory whose registration stage never began')
    parser.add_argument('--resume-inventory', type=Path, help='stopped run with an accepted inventory Open and a refused Part batch')
    parser.add_argument('--resume-tokenizer', type=Path, help='stopped run with completed Inventory and an incomplete TKR1 session')
    parser.add_argument('--tokenizer-clock-checkpoint', type=Path,
                        help='stopped pre-submission retry of the same tokenizer run with a later clock')
    parser.add_argument('--isolated-node', type=Path,
                        help='private node executable with operator-controlled heartbeat templates')
    parser.add_argument('--resume-studio', type=Path, help='stopped run with registration complete and no Studio claim sent')
    parser.add_argument('--resume-settlement', type=Path, help='resume an audited receipt from a settlement checkpoint or a legacy receipt result')
    parser.add_argument('--resume-claim', type=Path, help='continue the same admitted Studio claim from a stopped run')
    queue = parser.add_mutually_exclusive_group()
    queue.add_argument('--prepare-funding', action='store_true',
                       help='confirm signer funding on fresh owned peers and stop before registration; continue with --resume-warmup')
    queue.add_argument('--studio-main-job', nargs='+', metavar='ARG',
                       help='QUEUE_ID OUTBOX [SCAN_FROM_BLOCK]: follow the local Studio queue and signed rail record')
    queue.add_argument('--studio-queue-submission', type=Path,
                        help='join Studio main using a JSON file with studioRun, outbox, rail and scanFromBlock')
    args = parser.parse_args()
    if args.studio_main_job is not None and len(args.studio_main_job) not in (2, 3):
        parser.error('--studio-main-job expects QUEUE_ID OUTBOX [SCAN_FROM_BLOCK]')
    config = json.loads(args.config.read_text())
    queue_requested = args.studio_queue_submission is not None or args.studio_main_job is not None
    if queue_requested and ('studio' not in config or args.resume_claim or args.resume_settlement):
        parser.error('the Studio queue source requires a Studio run before claim admission')
    continuation = None
    if 'studio' in config and not args.prepare_funding:
        def continuation(registration, clients, step, logs, executor_bond):
            if args.resume_settlement is not None:
                return resume_receipt_settlement(config, args.output, args.resume_settlement, registration, clients, step, executor_bond)
            if args.resume_claim is not None:
                return resume_admitted_studio(config, args.output, args.resume_claim, registration, clients, step, logs, executor_bond)
            if queue_requested:
                return follow_studio_queue_submission(config, args.output, registration, clients, step, logs, executor_bond,
                                                      args.studio_queue_submission, main_job=args.studio_main_job)
            return studio_lifecycle(config, args.output, registration, clients, step, logs, executor_bond)
    result = run(config, args.output, continuation, args.resume_warmup, resume_inventory=args.resume_inventory,
                 resume_tokenizer=args.resume_tokenizer, tokenizer_clock_checkpoint=args.tokenizer_clock_checkpoint,
                 isolated_node=args.isolated_node, resume_studio=args.resume_studio,
                 resume_claim=args.resume_claim, resume_settlement=args.resume_settlement, prepare_funding=args.prepare_funding)
    print(json.dumps(result))
    return 3 if result.get('status') in ('ticket-lost', 'receipt-deadline-passed-unspent') else 0


if __name__ == '__main__':
    raise SystemExit(main())
