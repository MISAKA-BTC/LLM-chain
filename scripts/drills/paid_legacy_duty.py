"""Submit one independent BASE0 claim or verifier/Court duty on the existing paid v9 peers.

Each request names card, fee_card, fee_point, fee_entry, fee_daa, fee_cap and
stage. Fee inputs belong to the named isolated drill card. Open takes type=open,
nonce (32 octets) and material_dir (the node’s configured retained-material directory).
Attest takes type=attest, claim and the accepted FPC1 material. Its card may be
a list of authorized drill-card indices in preference order. The driver waits
for Final and the actual draw before signing with a selected card. Reserve takes
type=reserve and claim. Prosecute takes type=prosecute, claim, leaf and the
independently retained FPC1 for an already faulty Final with a live reservation.
The original DAA fences, maturity, draw, licence and Court obligations apply.
The three nodes must already mine and serve the material through their configured
providers. A successful submission is recorded only after selected acceptance
and the committed native effect. Keep the FPC1 through its signed retention term.
"""
import argparse
from contextlib import ExitStack, closing
from tempfile import NamedTemporaryFile
from types import SimpleNamespace
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

from check_moe3_award import read_state
from misaka_wrpc_json import WsRpc
from palw_devnet_volume import S3_DEFAULT_RUN_GROWTH, S3_FREE_FLOOR, volume_writer
from protected_claim_observation import block_read, chain_read, hash64, require


def run(args, log, *, peers=None, advance=None, check=None):
    with args.request.open() as stream:
        request = json.load(stream)
    stage = request['stage']
    role = stage['type']
    require(role in ('open', 'attest', 'reserve', 'prosecute'), 'unknown duty')
    if role == 'open':
        material = Path(stage['material_dir'])
        require(material.is_absolute() and material.stat().st_dev == args.output.parent.stat().st_dev,
                'the new FPC1 must use the budgeted volume and an absolute path')
    start_free = shutil.disk_usage(args.output.parent).free
    end = time.monotonic() + args.timeout

    def budget():
        if check:
            check()
        free = shutil.disk_usage(args.output.parent).free
        require(time.monotonic() < end, 'wall time exceeded')
        require(free >= args.min_free_bytes and start_free - free < args.max_growth_bytes, 'disk budget exceeded')

    def record(**data):
        log.write(json.dumps(data, separators=(',', ':')) + '\n')
        log.flush()

    with ExitStack() as stack:
        if peers is None:
            peers = [stack.enter_context(closing(WsRpc('127.0.0.1', port))) for port in args.ports]
        require(len(peers) == 3, 'three private peers required')
        genesis = json.loads(subprocess.check_output([
            args.reader.resolve(), '--describe', args.config.resolve(), args.profile
        ], timeout=args.timeout))['genesis']
        for peer in peers:
            block_read(peer, genesis)

        def common_tip():
            while True:
                budget()
                tips = [peer.call('getBlockDagInfo')['sink'] for peer in peers]
                if len(set(tips)) == 1:
                    return hash64(tips[0])
                time.sleep(0.25)

        before = common_tip()
        initial_height = block_read(peers[0], before)['header']['blueScore']
        card = request['card']
        build_request = args.request.resolve()
        if role == 'prosecute':
            _, prior = read_state(args, peers, before, '--read-legacy-duty', [hash64(stage['claim']), str(card)])
            require(prior['final'] and prior['reserved'] and prior['courtCollection'] is None,
                    'expected a reserved Final without a previous Court collection')
        if role == 'attest':
            claim = hash64(stage['claim'])
            candidates = card if isinstance(card, list) else [card]
            require(candidates and all(type(i) is int and i >= 0 for i in candidates)
                    and len(set(candidates)) == len(candidates), 'expected distinct authorized attestor card indices')
            while True:
                _, duty = read_state(args, peers, before, '--read-legacy-duty', [claim, str(candidates[0])])
                require(duty['present'] and not duty['voided'] and not duty['certificationClosed'],
                        'no live claim or certification for attestation')
                if duty['drawResolved'] and duty['final']:
                    card = next((i for i in candidates if i in duty['availableAttestorCards']), None)
                    require(card is not None, 'no authorized card has an outstanding selected verifier duty')
                    break
                previous = before
                while before == previous:
                    budget()
                    require(block_read(peers[0], before)['header']['blueScore'] - initial_height < args.max_blocks,
                            'attestor draw exceeded block budget')
                    if advance:
                        advance(None)
                    else:
                        time.sleep(0.25)
                    before = common_tip()
            resolved = stack.enter_context(NamedTemporaryFile(mode='w', dir=args.output.parent))
            json.dump(dict(request, card=card), resolved)
            resolved.flush()
            build_request = Path(resolved.name)
        require(block_read(peers[0], before)['header']['blueScore'] - initial_height < args.max_blocks,
                'no remaining block budget for duty submission')
        _, built = read_state(args, peers, before, '--build-legacy-duty', [build_request])
        claim = hash64(built['claim'])
        require(len(built['transactions']) == 1 and stage.get('claim', claim) == claim, 'different duty carrier')
        budget()
        tx = peers[0].call('submitTransaction', {'transaction': built['transactions'][0], 'allowOrphan': False})
        txid = hash64(tx['transactionId'])
        record(genesis=genesis, stage=role, claim=claim, card=card, submitted=txid, before=before)
        if advance:
            advance(txid)
        previous = before
        while True:
            tip = common_tip()
            if tip != previous:
                path = chain_read(peers[0], before, args.max_blocks, tip=tip)
                accepted = [r['acceptingBlockHash'] for r in path['acceptedTransactionIds'] if txid in r['acceptedTransactionIds']]
                require(len(accepted) <= 1, 'multiple accepting blocks')
                committed_duty = role in ('attest', 'prosecute')
                if accepted and (not committed_duty or tip != accepted[0]):
                    for peer in peers[1:]:
                        remote = chain_read(peer, before, args.max_blocks, tip=tip)
                        require(remote == path, 'peer acceptance differs')
                    # PALW commits a selected parent's state in its child's header.
                    # A later tip can include another Court action on the same claim.
                    observation = tip
                    if committed_duty:
                        chain = path['addedChainBlockHashes']
                        require(accepted[0] in chain, 'acceptance is outside the selected path')
                        position = chain.index(accepted[0]) + 1
                        require(position < len(chain), 'missing selected child of the accepting block')
                        observation = chain[position]
                    capture, state = read_state(args, peers, observation, '--read-legacy-duty', [claim, str(card)])
                    if committed_duty:
                        require(capture['parent'] == accepted[0], 'duty receipt does not open its accepting parent')
                    done = {'open': state['present'] and (state['unspent'] or 0) > 0,
                            'attest': state['attested'] and (state['gateCLotSompi'] or 0) > 0,
                            'reserve': state['reserved'], 'prosecute': (state['collectedSompi'] or 0) > 0}[role]
                    if role == 'prosecute':
                        require(done and state['courtCollection'] is not None,
                                'accepted Court carrier did not produce the first funded conviction')
                    if role == 'attest':
                        lot = state['gateCLot']
                        require(done and state['positiveAttestation'] and state['drawn'] and state['claim'] == claim
                                and lot and lot['held'] is True and lot['claim'] == claim
                                and lot['remainingSompi'] == state['gateCLotSompi'] == state['attestorLockSompi']
                                and all(lot[k] == built[k] for k in ('verifier', 'model', 'owner', 'fundingBond')),
                                'accepted attestation or Gate C collateral differs from the signed job and selected verifier')
                    if done:
                        result = dict(stage=role, genesis=genesis, accepted=accepted[0], selectedChild=observation, claim=claim, card=card, state=state, submitted=txid)
                        if role == 'open':
                            result['material'] = str(Path(stage['material_dir']) / (claim + '.material'))
                        record(**result)
                        return result
                previous = tip
            if advance:
                require(block_read(peers[0], tip)['header']['blueScore'] - initial_height < args.max_blocks,
                        'duty acceptance exceeded block budget')
                budget()
                advance(None)
            time.sleep(0.25)


def resolve_final_change(paid, clients, config, directory, awarded_claim, index, request):
    """Use a confirmed change output of this job's Final carrier for a later duty."""
    from paid_qf1_run import published_ids
    from rfc12_acceptance_observe import rfc12_state_value

    require(type(index) is int and 11 <= index <= 13 and len(clients) == 3,
            'expected three peers and a Final funding index from 11 to 13')
    require(not {'fee_card', 'fee_point', 'fee_entry', 'fee_daa'}.intersection(request),
            'Final change conflicts with explicit fee funding')
    cap = request.get('fee_cap', paid.job['fee_cap'])
    require(type(cap) is int and 0 < cap <= paid.job['fee_cap'], 'invalid Final change fee cap')
    split = json.loads((config / 'paid/split.json').read_bytes())
    final = json.loads((directory / 'result.json').read_bytes())
    submitted = json.loads((directory / 'final-submitted.json').read_bytes())
    packet = submitted['packet']
    body = json.loads((directory / 'final-block.json').read_bytes())
    require(final['claim'] == packet['result']['claim'] == awarded_claim and final['work'] == packet['result']['work']
            and body['header']['hash'] == final['finalBlock'], 'different Final job or carrying block')
    selected = block_read(clients[0], final['finalBlock'], transactions=True)
    require(selected['header'] == body['header'] and selected['verboseData']['isChainBlock'] is True,
            'Final carrier is outside the selected history')
    txs = packet['result']['transactions']
    ids = published_ids(txs, body['transactions'])
    require(len(txs) == 3 and all(ids) and ids == submitted['transactionIds']
            and published_ids(txs, selected['transactions']) == ids, 'different signed Final carriers')
    previous = dict(transactionId=hash64(split['id']), index=index)
    matches = [(tx, txid) for tx, txid in zip(txs, ids) if len(tx['inputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == previous]
    require(len(matches) == 1, 'expected one Final carrier for the allocated fee')
    tx, txid = matches[0]
    require(len(tx['outputs']) == 1, 'expected one Final change output')
    change = tx['outputs'][0]
    original = split['transaction']['outputs'][index]
    require(change['scriptPublicKey'] == original['scriptPublicKey'] and 0 < change['value'] < original['value'],
            'Final change differs from the drill payer')
    point = f'{hash64(txid)}:0'
    reads = [rfc12_state_value(c, [point]) for c in clients]
    entry = reads[0]['pointStates'][point]
    require(entry and entry['isCoinbase'] is False and entry['amount'] == change['value']
            and entry['scriptPublicKey'] == change['scriptPublicKey'] and all(
                r['virtualSelectedParent'] == reads[0]['virtualSelectedParent'] and r['pointStates'][point] == entry for r in reads),
            'Final fee change is spent or differs across peers')
    request.update(fee_card=4, fee_point=dict(transactionId=txid, index=0), fee_daa=entry['blockDaaScore'],
                   fee_entry=dict(value=change['value'], scriptPublicKey=change['scriptPublicKey']), fee_cap=cap)


def validate_duty_order(duties):
    import re
    require(isinstance(duties, list) and len(duties) <= 16, 'at most 16 ordered legacy duties')
    changes = [item['final_change'] for item in duties if 'final_change' in item]
    require(all(type(i) is int and 11 <= i <= 13 for i in changes) and len(set(changes)) == len(changes),
            'invalid or duplicate Final change allocation')
    names = {}
    for duty in duties:
        name = duty['name']
        require(isinstance(name, str) and re.fullmatch('[A-Za-z0-9_-]{1,48}', name) and name not in names,
                'invalid or repeated legacy duty name')
        require(duty['phase'] in ('before_service', 'before_settlement_observation'), 'invalid legacy duty phase')
        use_held = duty.get('attest_held_original', False)
        require(type(use_held) is bool and (not use_held or (
                duty['phase'] == 'before_settlement_observation' and not {'claim_from', 'material_from'}.intersection(duty))),
                'held original requires a separate post-award attestation')
        for key in ('claim_from', 'material_from'):
            if key in duty:
                require(duty[key] in names and (names[duty[key]] == 'before_service' or
                        duty['phase'] == 'before_settlement_observation'), 'duty reference must precede execution')
        names[name] = duty['phase']


def run_configured(paid, clients, reader, config, directory, advance, phase, awarded_claim, *, held_original=None):
    """Execute paid.job['legacy_duties'] under its existing host lease and controlled miner.

    Each list item has phase (before_service or before_settlement_observation),
    name, and request (JSON object or file). Optional claim_from and material_from
    name an earlier successful duty in the same job. Fees in each request must
    use separate ordinary fee UTXOs. Results retain their original phase and
    selected child for subsequent stopped-ledger checks. An attest duty in
    before_settlement_observation may set attest_held_original=true to use the
    normal producer's just-accepted held claim and original FPC1.
    final_change may name one of the three original Final funding indices
    (11 through 13) to pay from its accepted change, once per job.
    """
    duties = paid.job.get('legacy_duties', [])
    validate_duty_order(duties)
    for duty in duties:
        name = duty['name']
        use_held = duty.get('attest_held_original', False)
        if duty['phase'] != phase:
            continue
        paid.check()
        request = duty['request']
        if isinstance(request, str):
            path = Path(request)
            require(path.is_absolute() and path.stat().st_size <= 65536, 'use an absolute request file under 64 KiB')
            request = json.loads(path.read_bytes())
        request = dict(request)
        stage = dict(request['stage'])
        if use_held:
            require(held_original and stage['type'] == 'attest' and not {'claim', 'material'}.intersection(stage)
                    and hash64(held_original['claim']) != awarded_claim, 'invalid held original attestation')
            stage.update(claim=held_original['claim'], material=held_original['path'])
        for key, field in [('claim_from', 'claim'), ('material_from', 'material')]:
            if key in duty:
                prior = json.loads((directory / ('legacy-' + duty[key] + '-result.json')).read_bytes())
                require(field not in stage or stage[field] == prior[field], 'named duty output differs from request')
                stage[field] = prior[field]
        if stage['type'] in ('reserve', 'prosecute'):
            require(hash64(stage['claim']) != hash64(awarded_claim),
                    'the independent Court duty targets the paid award claim')
        request['stage'] = stage
        if 'final_change' in duty:
            resolve_final_change(paid, clients, config, directory, awarded_claim, duty['final_change'], request)
        stem = 'legacy-' + name
        request_file = directory / (stem + '-request.json')
        with request_file.open('x') as stream:
            json.dump(request, stream)
        output = directory / (stem + '.jsonl')
        args = SimpleNamespace(request=request_file, output=output, reader=Path(reader), config=Path(config),
                               profile='fow1-paid-qf1-v1', min_free_bytes=paid.floor, max_growth_bytes=paid.growth,
                               timeout=max(1, int(paid.deadline - time.monotonic())), max_blocks=paid.job['max_blocks'])
        with output.open('x') as stream:
            try:
                result = run(args, stream, peers=clients, advance=advance, check=paid.check)
            except Exception as error:
                stream.write(json.dumps({'error': str(error)}) + '\n')
                raise
        paid.check()
        with (directory / (stem + '-result.json')).open('x') as stream:
            json.dump(result, stream)

    if phase == 'before_settlement_observation' and 'legacy_market_seed_cap_sompi' in paid.job:
        from paid_legacy_market import apply
        apply(paid, clients, reader, config, directory, advance)

    if phase == 'before_settlement_observation' and 'legacy_retirement' in paid.job:
        from paid_model_retirement import apply
        apply(paid, clients, reader, config, directory, advance)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ('reader', 'config', 'request', 'output'):
        p.add_argument('--' + name, required=True, type=Path)
    p.add_argument('--ports', type=int, nargs=3, required=True)
    p.add_argument('--timeout', required=True, type=int)
    p.add_argument('--max-blocks', required=True, type=int)
    p.add_argument('--min-free-bytes', type=int, default=S3_FREE_FLOOR)
    p.add_argument('--max-growth-bytes', type=int, default=S3_DEFAULT_RUN_GROWTH)
    args = p.parse_args()
    args.profile = 'fow1-paid-qf1-v1'
    require(len(set(args.ports)) == 3 and min(args.timeout, args.max_blocks, args.min_free_bytes, args.max_growth_bytes) > 0,
            'three local peers and positive budgets required')
    with volume_writer(args.output.parent, args.min_free_bytes, args.max_growth_bytes), args.output.open('x') as log:
        try:
            run(args, log)
        except Exception as error:
            log.write(json.dumps({'error': str(error)}) + '\n')
            raise


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(error, file=sys.stderr)
        sys.exit(1)
