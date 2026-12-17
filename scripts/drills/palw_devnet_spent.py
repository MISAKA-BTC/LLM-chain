"""Read the actual signed award and a later selected state from the owned peers."""
import hashlib
import json
from pathlib import Path
import subprocess

from protected_claim_observation import block_read, hash64, read_claim_detail, require
from protected_registration_workflow import write_new


# The node reconstructs and verifies the full parent state once per page.
CARRIAGE_PAGE_BYTES = 1 << 20


def pinned_carriage(client, block, output=None):
    offset, total, identity = 0, None, None
    digest = hashlib.sha256()
    while total is None or offset < total:
        page = client.call('getPalwStateCarriage', dict(blockHash=block, offset=offset, limitBytes=CARRIAGE_PAGE_BYTES))
        require(page['available'] is True, f"state page unavailable at {block} offset {offset}: {page.get('reason')!r}")
        require(page['offset'] == offset and page['header']['hash'] == block, 'state page moved')
        here = (hash64(page['parentHeader']['hash']), hash64(page['stateRoot']), page['totalBytes'])
        if total is None:
            identity, total = here, here[2]
            require(0 < total <= 64 << 20, 'native receipt post-state exceeds audit budget')
        require(here == identity, 'state page changed its point, root or extent')
        chunk = bytes.fromhex(page['bytes']) if isinstance(page['bytes'], str) else bytes(page['bytes'])
        require(0 < len(chunk) <= min(CARRIAGE_PAGE_BYTES, total-offset), 'invalid state page extent')
        digest.update(chunk)
        if output is not None:
            output.write(chunk)
        offset += len(chunk)
    return dict(parent=identity[0], root=identity[1], bytes=total, sha256=digest.hexdigest())


def award_carriage(client, block, dest, retained, field):
    with dest.open('xb') as stream:
        if retained is None:
            return pinned_carriage(client, block, stream)
        audit_dir, report = retained
        row = report[field]
        size = row['bytes']
        require(type(size) is int and 0 < size <= 64 << 20, 'invalid retained award carriage length')
        with (audit_dir / dest.name).open('rb') as source:
            data = source.read(size + 1)
        require(len(data) == size and hashlib.sha256(data).hexdigest() == row['sha256'], 'retained award carriage differs')
        stream.write(data)
        return row


def check_consumed(clients, cfg, policy, expected, claim, receipt, payout, directory, validator, *, award_audit=None):
    node = clients[0]
    selected = hash64(node.call('getBlockDagInfo')['sink'])
    state_path = directory / 'spent-state.borsh'
    with state_path.open('xb') as stream:
        rows = [pinned_carriage(node, selected, stream)]
    rows.extend(pinned_carriage(client, selected) for client in clients[1:])
    require(len(rows) == 3 and rows[1:] == rows[:-1], 'three private peers disagree on the pinned receipt post-state')
    parent_path = directory / 'award-parent.borsh'
    retained = None
    if award_audit is not None:
        report = json.loads((award_audit / 'result.json').read_bytes())
        require(report['audit']['receipt'] == receipt and report['audit']['claim'] == claim and report['workerOutpoint'] == payout['outpoint'],
                'retained award belongs to another receipt, claim or worker output')
        retained = award_audit, report
    parent = award_carriage(node, receipt, parent_path, retained, 'awardParent')
    award = block_read(node, receipt, transactions=True)
    require(parent['parent'] == award['verboseData']['selectedParentHash'], 'receipt carriage names another parent')
    child = block_read(node, payout['child'])
    require(child['verboseData']['isChainBlock'] and child['verboseData']['selectedParentHash'] == receipt,
            'payment child no longer commits the award state')
    award_path = directory / 'award-applied.borsh'
    applied = award_carriage(node, payout['child'], award_path, retained, 'awardApplied')
    require(applied['parent'] == receipt, 'payment child carries another applied state')
    coinbase = bytes.fromhex(award['transactions'][0]['payload'])
    require(len(coinbase) >= 16, 'award coinbase omits subsidy')
    final_daa = json.loads(read_claim_detail(node, claim)['viewJson'])['claim']['phaseDaa']
    cursor = award['verboseData']['selectedParentHash']
    ancestors = []
    for _ in range(12000):
        block = block_read(node, cursor)
        header = block['header']
        require(block['verboseData']['isChainBlock'] and header['hash'] == cursor, 'beacon ancestor changed')
        ancestors.append(dict(block=cursor, daa=header['daaScore'], algo=header['powAlgoId']))
        if cursor == expected['genesisHash'] or (header['daaScore'] < final_daa and header['powAlgoId'] in (6, 9)):
            break
        cursor = block['verboseData']['selectedParentHash']
    else:
        raise ValueError('beacon history exceeded audit budget')
    request = dict(policy=str(policy), salt=cfg['registration']['salt'], genesis=expected['genesisHash'],
                   consensusParamsId=expected['consensusParamsId'], claim=claim, receipt=award['header'], paymentChild=child['header'], awardAppliedRoot=applied['root'],
                   payoutAcceptedDaa=payout['output']['blockDaaScore'], awardParentRoot=parent['root'], subsidy=int.from_bytes(coinbase[8:16], 'little'),
                   root=rows[0]['root'], statePoint=rows[0]['parent'], ancestors=ancestors)
    capture = directory / 'spent-capture.json'
    write_new(capture, request)
    process = subprocess.run([str(Path(validator).resolve(strict=True)), str(capture), str(state_path), str(parent_path), str(award_path)], capture_output=True, timeout=240)
    (directory / 'spent-audit.stderr').write_bytes(process.stderr)
    require(process.returncode == 0, f'native consumed receipt audit exited {process.returncode}: {process.stderr[:500]!r}')
    report = json.loads(process.stdout)
    require(report['nativeAdmissionError'] == 'QuantumAlreadySpent' and report['receipt'] == receipt
            and report['awardParentRoot'] == parent['root'] and report['claim'] == claim and report['stateRoot'] == rows[0]['root'], 'native rejection differs from the award')
    require(report['awardAccounting']['root'] == applied['root'], 'native award accounting has another applied root')
    for client in clients:
        require(all(block_read(client, block)['verboseData']['isChainBlock']
                    for block in (receipt, payout['acceptingBlock'], selected)),
                "payout or audited state left a peer's selected chain")
    return dict(audit=report, peers=rows, selectedBlock=selected, awardParent=parent, awardApplied=applied,
                workerOutpoint=payout['outpoint'], workerUtxo=payout['output'], exitCode=process.returncode)
