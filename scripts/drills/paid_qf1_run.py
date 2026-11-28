"""Submit one real-model paid trial on three running local peers.

The isolated genesis, admission YES and registered fixed-scale Qwen3-8B class
must already be on all peers. The preparation child opens the state immediately
after the joint TB1 preparation. Holders and normal block production must remain
active throughout. Set the local clock so the selected panel has time to replay.

Use absolute paths to the real artifact, tokenizer, UTF-8 job and private seed
files. Each fee input names point {transactionId,index}, its RPC output,
accepting_daa, payer_seed, and fee_cap (sompi). Use distinct spendable inputs.
The close request includes artifact, tokenizer, job, owner_seed, funder_seed,
accepted (common YES block), beneficiary, accounting, nonce (32 octets), slot,
decode_limit, max_leaves, deadline_exclusive, close_funding, program_funding.
The quote object supplies funding_bond, valid_from, deadline, limits and
price_limits. Amount fields and basis-point fields mirror Moe2QuantityLimits
and Moe2PriceLimits. The driver derives the quote anchor and close parent.

Original, replay and final requests each supply artifact, tokenizer and job.
Their operation objects carry stage plus, respectively, owner_seed/producer_seed/
producer_bond/fees[3], panel_seed/fee, and fees[3]. All seed files hold raw
32 bytes. The driver fills the accepted close, slot and Original block.
A losing signed trial exits 3 after recording its actual ticket. A successful
run writes the selected child, Final block, work, attempt and observed roots.
"""
from paid_profiles import PAID_FAST, PAID_V9, PAID_PROFILES
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from misaka_wrpc_json import PaidPeerRpc
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, chain_read, hash64, require
from paid_moe3_source import publish


def signed_carrier(tx):
    """RPC adds verbose metadata to both the transaction and its outputs."""
    fields = ('version', 'lockTime', 'subnetworkId', 'gas', 'payload', 'mass')
    body = {key: tx[key] for key in fields}
    for group in ('inputs', 'outputs'):
        body[group] = [{k: v for k, v in part.items() if k != 'verboseData'} for part in tx[group]]
    return body


def paid_end_reply(clients, tip, request, actor, maximum, output, prior_dirs):
    """Retain a common reply once. On resume, recheck its selected header on every peer."""
    prefix = b'TB1MREP1'.hex() + actor

    def body_key(block):
        return block['header'], [signed_carrier(tx) for tx in block['transactions']]

    def check_marker(block):
        require(any(tx['payload'].startswith(prefix) for tx in block['transactions']),
                'retained paid End reply belongs to another request')

    saved = next((d/output.name for d in [output.parent, *prior_dirs] if (d/output.name).is_file()), None)
    if saved:
        body = json.loads(saved.read_bytes())
        check_marker(body)
        for peer in clients:
            block = peer.call('getBlock', {'hash': body['header']['hash'], 'includeTransactions': False})['block']
            require(block['header'] == body['header'] and block['verboseData']['isChainBlock'] is True,
                    'retained paid End reply left the selected branch')
    else:
        paths = [chain_read(c, request, maximum, tip=tip, include_transactions=False)['addedChainBlockHashes']
                 for c in clients]
        require(paths[1:] == paths[:-1], 'public End request left the common selected branch')
        matches = []
        for h in paths[0]:
            block = block_read(clients[0], h, transactions=True)
            if any(tx['payload'].startswith(prefix) for tx in block['transactions']):
                matches.append(block)
        require(len(matches) == 1, 'expected one selected reply for the public End position')
        body = matches[0]
        for peer in clients[1:]:
            other = block_read(peer, body['header']['hash'], transactions=True)
            require(other['verboseData']['isChainBlock'] and body_key(other) == body_key(body),
                    'pruned peers cannot supply the same paid End reply')
    if saved != output:
        publish(output, body)
    return output


def retained_carrier_id(signed, observed):
    matches = [tx for tx in observed if tx.get('payload') == signed['payload']]
    if not matches:
        return None
    require(len(matches) == 1 and signed_carrier(matches[0]) == signed_carrier(signed),
            'retained carrier differs from signed transaction')
    return matches[0]['verboseData']['transactionId']


def published_ids(txs, observed):
    """Reused action tags are legal. A shared fee input must spend exactly as signed."""
    def inputs(tx):
        return {(i['previousOutpoint']['transactionId'], i['previousOutpoint']['index']) for i in tx['inputs']}
    ids = []
    for signed in txs:
        fees = inputs(signed)
        require(fees, 'journaled paid carrier has no fee inputs')
        matches = [tx for tx in observed if fees.intersection(inputs(tx))]
        ids.append(exact_spend(signed, matches) if matches else None)
    return ids


def exact_spend(signed, matches):
    require(len(matches) == 1 and signed_carrier(matches[0]) == signed_carrier(signed),
            'paid carrier fee input spent by a different transaction')
    return matches[0]['verboseData']['transactionId']


def verify_marker(block, packet):
    marker = packet.get('marker', packet.get('freeze'))
    if marker:
        coinbase = bytes.fromhex(block['transactions'][0]['payload'])
        start = 19 + coinbase[18]
        require(coinbase[start:start+64].hex() == marker, 'native coinbase action marker differs')


def publication_record(stage, genesis, close, tip, before, request, packet, pending=None):
    require(stage in ('replay', 'final') and request['operation']['stage'] == stage
            and close == packet['close'] and before['certificate'] == packet['certificate'],
            'signed stage differs from its request or signing certificate')
    journal = dict(stage=stage, genesis=genesis, close=close, tip=tip, before=before, request=request, packet=packet)
    if stage == 'replay':
        require(pending is not None and pending['selectedChild'] == tip
                and pending['consumers']['claim'] == packet['result']['claim'],
                'journaled Replay needs the pending observation at its signing cut')
        journal['pendingConsumers'] = pending
    return journal


def selected_publication(clients, journal, tip, limit, budget):
    """Recover an intact carrier group only on the agreed selected suffix."""
    paths = [chain_read(c, journal['tip'], limit, tip=tip, include_transactions=False)['addedChainBlockHashes']
             for c in clients]
    require(paths[1:] == paths[:-1], 'paid publication selected ancestry differs')
    txs = journal['packet']['result']['transactions']
    for child in paths[0]:
        budget()
        block = block_read(clients[0], child, transactions=True)
        ids = published_ids(txs, block['transactions'])
        if any(ids):
            require(all(ids), 'paid publication split across selected blocks')
            for peer in clients[1:]:
                other = block_read(peer, child, transactions=True)
                require(published_ids(txs, other['transactions']) == ids and other['header'] == block['header'],
                        'selected paid publication differs between peers')
            return child, block, ids
    return None


def publish_carriers(client, txs, *, journal_peers=None, restored_original=False):
    """Check every retained pool for conflicts before sending missing carriers to the publishing peer."""
    retained = [None] * len(txs)
    if journal_peers is not None or restored_original:
        for peer in journal_peers if journal_peers is not None else [client]:
            entries = peer.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
            pool = [entry['transaction'] for entry in entries]
            if journal_peers is not None:
                ids = published_ids(txs, pool)
            else:
                ids = [retained_carrier_id(tx, pool) for tx in txs]
            if peer is client:
                retained = ids
    return [txid if txid is not None else
            client.call('submitTransaction', dict(transaction=tx, allowOrphan=False))['transactionId']
            for tx, txid in zip(txs, retained)]


def main(argv=None, advance=None, *, resume=None, stop_at_mature=False):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--profile', choices=PAID_PROFILES, default=PAID_V9)
    parser.add_argument('--fixture', type=Path, required=True)
    parser.add_argument('--config', type=Path, required=True)
    parser.add_argument('--ports', type=int, nargs=3, required=True, metavar=('PRODUCER', 'PANEL', 'OBSERVER'))
    parser.add_argument('--preparation-child', type=hash64, required=True)
    for role in ('close', 'original', 'replay', 'final'):
        parser.add_argument('--' + role, type=Path, required=True, help='local JSON request for this stage')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--timeout', type=int, required=True, help='total run budget in seconds')
    parser.add_argument('--max-blocks', type=int, required=True, help='maximum chain advance per submission')
    parser.add_argument('--min-free-bytes', type=int, default=12 * 1024**3)
    parser.add_argument('--max-growth-bytes', type=int, default=256 * 1024**2)
    args = parser.parse_args(argv)
    require(len(set(args.ports)) == 3 and args.timeout > 0 and args.max_blocks > 0 and args.min_free_bytes > 0 and args.max_growth_bytes > 0,
            'three distinct local peers and positive budgets required')
    profile = args.profile
    args.output.mkdir(parents=True, exist_ok=False)
    start_free = shutil.disk_usage(args.output).free
    require(start_free >= args.min_free_bytes + args.max_growth_bytes, 'insufficient free space for the trial and reserve')
    deadline = time.monotonic() + args.timeout

    def remaining():
        left = deadline - time.monotonic()
        require(left > 0, 'paid trial exceeded wall clock budget')
        free = shutil.disk_usage(args.output).free
        require(free >= args.min_free_bytes and start_free - free < args.max_growth_bytes, 'paid trial hit disk budget')
        return left

    def run(command, *params):
        argv = [str(args.fixture), command, str(args.config), profile, *map(str, params)]
        with subprocess.Popen(argv, stdout=subprocess.PIPE) as child:
            try:
                while True:
                    try:
                        output, _ = child.communicate(timeout=min(0.5, remaining()))
                        break
                    except subprocess.TimeoutExpired:
                        continue
                if child.returncode:
                    raise subprocess.CalledProcessError(child.returncode, argv)
                remaining()
                return json.loads(output)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()

    def save(name, value):
        path = args.output / name
        publish(path, value)
        return path

    with ExitStack() as stack:
        clients = [stack.enter_context(closing(PaidPeerRpc('127.0.0.1', p))) for p in args.ports]
        plan = run('--describe')
        genesis = plan['genesis']
        for c in clients:
            status = c.call('getPalwNodeStatus')
            require(status['genesisHash'] == genesis and status['consensusParamsId'] == plan['consensusParamsId']
                    and status['pruningImportStable'], 'peer has a different genesis, rules, or an active import')
        def common_tip():
            while True:
                remaining()
                tips = [c.call('getBlockDagInfo')['sink'] for c in clients]
                if len(set(tips)) == 1:
                    return hash64(tips[0])
                time.sleep(0.25)

        def from_state(client, child, command, *params):
            with tempfile.NamedTemporaryFile(dir=args.output) as fd:
                cut = pinned_carriage(client, child, fd)
                fd.flush()
                result = run(command, fd.name, cut['parent'], cut['root'], *params)
                if command == '--read-paid-qf1':
                    result['stateRoot'] = cut['root']
                    result['carriageSha256'] = cut['sha256']
                return result

        def wait_state(client, condition, *params):
            previous = None
            start = block_read(client, common_tip())['header']['blueScore']
            while True:
                tip = common_tip()
                if tip != previous:
                    require(block_read(client,tip)['header']['blueScore'] - start <= args.max_blocks, 'state wait exceeded block budget')
                    audit = from_state(client, tip, '--read-paid-qf1', *params)
                    if condition(audit):
                        return tip, audit
                    previous = tip
                if advance:
                    advance(None)
                time.sleep(0.25)

        def observe_paid_end(claim, close_file, original_block):
            fees = [json.loads((args.config / f'holder-{i}/ready-fees.json').read_bytes()) for i in range(3)]
            require({a['actor'] for a in fees[0].get('panel_answers', [])} == {'public_last_chunk', 'public_end'}
                    and all((row.get('panel_material') or {}).get('public_request') for row in fees[1:]),
                    'paid End evidence requires a fresh fast fixture with funded public requests and answers')
            # The two requesters and the supplier have different dedicated fees.
            # Freeze on an agreed selected child before reading either response.
            start = block_read(clients[0], common_tip())['header']['blueScore']
            prior_dirs = []
            if resume:
                prior, checkpoint = resume
                prior_dirs = [prior, *map(Path, checkpoint.get('relayReports', [])),
                              *(Path(journal).parent for journal in checkpoint.get('stageJournals', {}).values())]
            replies = [None, None]
            while True:
                tip = common_tip()
                header = block_read(clients[0], tip)['header']
                require(header['blueScore'] - start <= args.max_blocks, 'paid End wait exceeded block budget')
                audit = from_state(clients[0], tip, '--read-paid-end', header['palwStateRoot'], claim)
                for i, (request, actor) in enumerate(zip(audit['requests'], audit['actors'])):
                    if request and replies[i] is None:
                        replies[i] = paid_end_reply(clients, tip, request, actor, args.max_blocks,
                                                    args.output / f'paid-end-reply-{i}.json', prior_dirs)
                if all(audit['requests']) and all(replies):
                    break
                require(audit['deadline'] is None or audit['daa'] < audit['deadline'],
                        'public End provision missed the original signed duty deadline')
                if advance:
                    advance(None)
                time.sleep(0.25)
            observations = [from_state(c, tip, '--read-paid-end', header['palwStateRoot'], claim,
                                       close_file, original_block, *replies) for c in clients]
            receipt = observations[0]
            require(observations[1:] == observations[:-1] and receipt['outcome'] == 'ChallengeNotEstablished'
                    and all(h == p['header']['hash'] for h,p in zip(receipt['replies'],
                        (json.loads(file.read_text()) for file in replies))), 'paid End Court evidence differs')
            save('paid-end-evidence.json', dict(**receipt, selectedChild=tip,
                 childStateCommitment=header['palwStateRoot'], peerIds=[c.call('getInfo')['p2pId'] for c in clients]))

        restored_original = None
        def submit(stage, client, built, journal=None):
            packet = built.get('result', built)
            txs = packet['transactions']
            require(txs, 'empty carrier group')
            before = common_tip()
            height = block_read(client, before)['header']['blueScore']
            if stage == 'original':
                # This durable boundary precedes any RPC publication. A failed
                # inference can safely restart up to here without another ticket.
                save('original-signed.json', built)
            if journal:
                selected = selected_publication(clients, journal, before, args.max_blocks, remaining)
                if selected:
                    carrying, body, ids = selected
                    verify_marker(body, packet)
                    save(stage+'-submitted.json', dict(before=journal['tip'], transactionIds=ids, packet=built))
                    return carrying, save(stage+'-block.json', body)
                stage_params = [close, claim] if stage == 'replay' else [close, claim, packet['work'], attempt]
                cuts = [from_state(peer, before, '--read-paid-qf1', *stage_params) for peer in clients]
                current = cuts[0]
                require(cuts[1:] == cuts[:-1] and current['original'] == journal['before']['original']
                        and current['certificate'] == built['certificate'],
                        'cannot resubmit outside the signed Original and certificate')
                if stage == 'replay':
                    require(current['approval'] is None and current['daa'] < current['drawDeadline']
                            and current['draw'] == journal['before']['draw']
                            and current['drawDeadline'] == journal['before']['drawDeadline'],
                            'saved Replay lacks its original live duty')
                else:
                    require(current['replayVerified'] and current['daa'] >= current['drawDeadline']
                            and current['workOwner'] is None and current['attemptOwner'] is None,
                            'saved Final lacks an unconsumed verified work and attempt')
            ids = publish_carriers(client, txs, journal_peers=clients if journal else None,
                                   restored_original=stage == 'original' and restored_original)
            save(stage + '-submitted.json', {'before': before, 'transactionIds': ids, 'packet': built})
            if advance:
                advance(ids[-1])
            cursor = before
            while True:
                tip = common_tip()
                if tip != cursor:
                    require(block_read(client, tip)['header']['blueScore'] - height <= args.max_blocks, 'block budget exceeded')
                    page = client.call('getVirtualChainFromBlock', {'startHash':cursor, 'includeAcceptedTransactionIds':False})
                    require(not page.get('removedChainBlockHashes'), 'submitted chain reorganized')
                    for carrying in page['addedChainBlockHashes']:
                        block = block_read(client, carrying, transactions=True)
                        have = {t['verboseData']['transactionId']: t for t in block['transactions']}
                        if any(i in have for i in ids):
                            require(all(i in have and have[i]['payload'] == t['payload'] for i,t in zip(ids,txs)),
                                    'funded carriers split across blocks or changed')
                            verify_marker(block, packet)
                            return carrying, save(stage + '-block.json', block)
                        cursor = carrying
                time.sleep(0.25)

        from tb1_resume_claim import accepted_certificates
        if resume:
            prior, checkpoint = resume
            tip = common_tip()
            require(tip == checkpoint['tip'] and genesis == checkpoint['genesis'], 'mature checkpoint chain changed')
            require(len({c.call('getInfo')['p2pId'] for c in clients}) == 3, 'expected three separate reopened peers')
            if checkpoint.get('stage') == 'before-original':
                close, slot = checkpoint['close'], checkpoint['slot']
                close_file = args.output/'close-block.json'
                for name in ('close-block.json','close-submitted.json','close-request.json'):
                    shutil.copyfile(prior/name, args.output/name)
                current = block_read(clients[0],tip,transactions=True)
                require(json.loads(close_file.read_text())['header']['hash'] == close, 'retained close body changed')
                if checkpoint.get('signedOriginal'):
                    restored_original = json.loads(Path(checkpoint['signedOriginal']).read_text())
                    require(restored_original['close'] == close and restored_original['result']['won'], 'saved signed Original mismatches close')
                def has_original(txs):
                    allowed = [] if not restored_original else [tx['payload'] for tx in restored_original['result']['transactions']]
                    return any(tx.get('payload','').startswith(b'TB1ORG01'.hex()) and tx['payload'] not in allowed for tx in txs)
                require(not has_original(current['transactions']), 'unapplied selected tip carries an Original')
                for c in clients:
                    pool = c.call('getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
                    require(not has_original([e['transaction'] for e in pool['mempoolEntries']]), 'pending Original in reopened mempool')
                selected_ids = [] if restored_original is None else [
                    retained_carrier_id(tx, current['transactions']) for tx in restored_original['result']['transactions']
                ]
                if any(selected_ids):
                    require(all(selected_ids), 'selected Original carriers missing')
                    # Its predecessor state has not folded the already selected Original.
                    receipts = [from_state(c,tip,'--read-paid-before-original',current['header']['palwStateRoot'],close_file,slot,
                                           checkpoint['registrationKey'],checkpoint['freeze'],args.output/'close-request.json') for c in clients]
                    require(all(r == receipts[0] and r['close'] == close for r in receipts), 'selected close differs before Original')
                    advance(None)
                    tip = common_tip()
                    current = block_read(clients[0],tip,transactions=True)
                known = None if not restored_original else from_state(clients[0],tip,'--read-paid-qf1',close,restored_original['result']['claim'])
                if known and known['original']:
                    accepted = known['original'][0]
                    block = block_read(clients[0],accepted,transactions=True)
                    ids = [retained_carrier_id(tx, block['transactions']) for tx in restored_original['result']['transactions']]
                    require(all(ids), 'selected Original carriers missing')
                    original_block = save('original-block.json',block)
                    claim,attempt = restored_original['result']['claim'],restored_original['attempt']
                    work = None
                    save('original-signed.json',restored_original)
                    save('original-submitted.json',dict(before=block['verboseData']['selectedParentHash'],
                         transactionIds=ids,packet=restored_original))
                else:
                    claim = original_block = work = attempt = None
                if original_block is None:
                    native = [from_state(c, tip, '--read-paid-before-original', current['header']['palwStateRoot'], close_file, slot,
                                     checkpoint['registrationKey'],checkpoint['freeze'],args.output/'close-request.json') for c in clients]
                    require(all(r == native[0] and r['close'] == close for r in native), 'reopened paid slot differs')
                    save('before-original-resume.json',dict(tip=tip, receipt=native[0]))
                require(original_block is not None or not checkpoint.get('stageJournals'),
                        'retained stage publications require their accepted Original')
            else:
                close, slot, claim, attempt = (checkpoint[k] for k in ('close','slot','claim','attempt'))
                certificates = accepted_certificates(clients, args.fixture, args.config, args.output, tip, close, profile=profile)
                require(certificates == checkpoint['certificates'] and certificates['certificates'], 'mature certificate pair changed')
                audit = from_state(clients[0], tip, '--read-paid-qf1', close, claim)
                require(audit == checkpoint['audit'] and audit['original'][0] == checkpoint['original']
                        and audit['approval'] is None and audit['daa'] < audit['drawDeadline'], 'Original or open replay duty changed')
                from paid_mature_checkpoint import RETAINED
                for name in RETAINED:
                    shutil.copyfile(prior/name, args.output/name)
                close_file, original_block = args.output/'close-block.json', args.output/'original-block.json'
                work = None
        else:
            close_request = json.loads(args.close.read_text())
            close_request['parent'] = common_tip()
            if isinstance(close_request.get('quote'), dict):
                child = block_read(clients[0], args.preparation_child)
                preparation = child['verboseData']['selectedParentHash']
                quote_anchor = block_read(clients[0], preparation)['verboseData']['selectedParentHash']
                declared = close_request['quote'].setdefault('quote_anchor', quote_anchor)
                require(declared == quote_anchor, 'quote anchor differs from the preparation parent')
            close_plan = save('close-request.json', close_request)
            built = from_state(clients[0], args.preparation_child, '--build-paid-qf1-close', close_plan)
            close, close_file = submit('close', clients[0], built)
            slot = built['slot']
            claim = original_block = work = attempt = None
        def consumers(stage, tip):
            template = json.loads(args.replay.read_text())
            template.update(close_block=str(close_file.resolve()),slot=slot,
                            operation=dict(stage='consumer_state',original_block=str(original_block.resolve())))
            spec = save(stage+'-consumer-request.json', template)
            native = from_state(clients[0],tip,'--execute-paid-qf1',spec)
            opening = accepted_certificates(clients,args.fixture,args.config,args.output,tip,close,profile=profile)
            row = native['result']
            require(row['point'] == opening['point'] and row['claim'] == claim and native['attempt'] == attempt,
                    'consumer state differs from the selected job')
            if stage == 'pending':
                keys = ('gateCertified','certifiedPayment','roundFinal','execCredited','workPaid','execSettled',
                        'fundingTemplate','marketAward','workOwner','attemptOwner','replayVerified')
                require(not any(row[k] for k in keys), 'pending Original advanced a consumer')
            else:
                require(row['replayVerified'] and row['workOwner'] == row['attemptOwner'] == claim, 'Final rights differ from Original')
            return save(stage+'-consumers.json',dict(selectedChild=tip, opening=opening, consumers=row))

        save('publication-version.json', dict(version=1, genesis=genesis, close=close))
        journals = checkpoint.get('stageJournals', {}) if resume else {}
        for stage, client, template in [('original',clients[0],args.original),('replay',clients[1],args.replay),('final',clients[0],args.final)]:
            if resume and original_block is not None and stage == 'original':
                continue
            if stage in journals:
                journal = json.loads(Path(journals[stage]).read_text())
                built = journal['packet']
                require(journal['stage'] == stage and journal['genesis'] == genesis
                        and journal['close'] == built['close'] == close and built['attempt'] == attempt
                        and built['result']['claim'] == claim, 'journaled stage belongs to a different paid Original')
                require(journal['request']['operation']['stage'] == stage and
                        journal['before']['certificate'] == built['certificate'], 'saved stage lacks its signing cut')
                audit = journal['before']
                require(journal == publication_record(stage, genesis, close, journal['tip'], audit, journal['request'],
                                                      built, journal.get('pendingConsumers')),
                        'incomplete saved paid publication')
                historical = [from_state(peer, journal['tip'], '--read-paid-qf1', close, claim) for peer in clients]
                require(all(cut == audit for cut in historical), 'saved signing cut differs from retained selected state')
                if stage == 'replay':
                    save('pending-consumers.json', journal['pendingConsumers'])
                save(stage+'-before.json', audit)
                save(stage+'-request.json', journal['request'])
                save(stage+'-publication.json', journal)
                carrying, _ = submit(stage, client, built, journal)
                if stage == 'final':
                    work = built['result']['work']
                continue
            spec = json.loads(template.read_text())
            require(spec['operation']['stage'] == stage, 'request selects another paid stage')
            spec.update(close_block=str(close_file.resolve()),slot=slot)
            if stage == 'original':
                tip, audit = wait_state(client, lambda row: row['certificate'] is not None, close)
            else:
                spec['operation']['original_block'] = str(original_block.resolve())
                condition = (lambda row: row['draw'] and len(row['draw']) == 1) if stage == 'replay' else (lambda row: row['replayVerified'] and row['daa'] >= row['drawDeadline'])
                tip, audit = wait_state(client, condition, close, claim)
                if profile == PAID_FAST and stage == 'replay' and not stop_at_mature:
                    observe_paid_end(claim, close_file, original_block)
                    tip, audit = wait_state(client, condition, close, claim)
            if stage == 'replay':
                consumers('pending',tip)
            if stop_at_mature and stage == 'replay':
                certificates = accepted_certificates(clients, args.fixture, args.config, args.output, tip, close, profile=profile)
                require(certificates['certificates'] and audit['original'][0] == json.loads(original_block.read_text())['header']['hash']
                        and audit['approval'] is None and audit['daa'] < audit['drawDeadline'], 'no mature open replay duty')
                return dict(tip=tip, blueScore=block_read(client,tip)['header']['blueScore'], genesis=genesis, close=close, slot=slot, claim=claim, attempt=attempt, audit=audit,
                            original=audit['original'][0], certificates=certificates, peers=[c.call('getInfo')['p2pId'] for c in clients])
            if stage == 'replay' and 'panel_seeds' in spec['operation']:
                seeds = spec['operation'].pop('panel_seeds')
                spec['operation']['panel_seed'] = seeds[audit['draw'][0]]
            save(stage + '-before.json', audit)
            request = save(stage + '-request.json',spec)
            if stage == 'original' and restored_original:
                require(restored_original['certificate'] == audit['certificate'], 'signing certificate changed')
                built = restored_original
            else:
                built = from_state(client, tip, '--execute-paid-qf1', request)
            if stage == 'original' and built.get('won') is False:
                save('result.json', built)
                raise SystemExit(3)
            packet = built['result']
            require(built['close'] == close and (attempt is None or built['attempt'] == attempt), 'EXEC identity changed')
            attempt = built['attempt']
            require(claim is None or packet['claim'] == claim, 'Original changed')
            claim = packet['claim']
            if stage in ('replay', 'final'):
                pending = json.loads((args.output/'pending-consumers.json').read_text()) if stage == 'replay' else None
                save(stage+'-publication.json', publication_record(stage, genesis, close, tip, audit, spec, built, pending))
            carrying, path = submit(stage, client, built)
            if stage == 'original':
                original_block = path
            elif stage == 'final':
                work = packet['work']
        tip, _ = wait_state(clients[2], lambda row: row.get('workOwner') == row.get('attemptOwner') == claim, close, claim, work, attempt)
        if profile == PAID_FAST and not (args.output/'paid-end-evidence.json').exists():
            observe_paid_end(claim, close_file, original_block)
        consumers('final',tip)
        rows = [from_state(c, tip, '--read-paid-qf1', close, claim, work, attempt) for c in clients]
        require(all(r == rows[0] for r in rows), 'peer Final state differs')
        certificates = accepted_certificates(clients, args.fixture, args.config, args.output, tip, close, profile=profile)
        require(certificates['certificates'] is not None
                and certificates['certificates']['execCertificate'] == built['certificate'],
                'paid Final lacks the linked EXEC and PANEL certificates for this close')
        save('certificates.json', certificates)
        save('result.json', {'genesis':genesis,'selectedChild':tip,'close':close,'slot':slot,'claim':claim,'work':work,
                             'attempt':attempt,'finalBlock':carrying,'state':rows[0]})

if __name__ == '__main__':
    main()
