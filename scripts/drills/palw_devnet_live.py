"""Read admission prerequisites from three native P200 nodes at one selected tip."""
from contextlib import ExitStack, closing
import json
from pathlib import Path
import time
import http.client

from misaka_wrpc_json import WsRpc
from palw_devnet_quote import price_probe, quote_status
from protected_claim_observation import hash64, read_claim_detail, require
from protected_registration_workflow import chain_identity, ContextMoved

FENCES = ('palw_protected_planning_v3', 'palw_model_bond_allocation_v1',
          'palw_tir_public_conviction_v1', 'palw_independently_work_certified_v1')


def native_view(client, view, key='', *, optional=False):
    reply = client.call('getPalwFenceSchedule', dict(view=view, key=key))
    require(reply['available'], f'native {view} view unavailable')
    if reply.get('found') is False:
        if optional:
            return None
        raise ValueError(f'native {view} row missing for {key}')
    return json.loads(reply['viewJson'])


def funding_candidates(config, boot, databases):
    rows = {}
    for index, peer in enumerate(config['peers']):
        for position, seat in enumerate([peer['seat'], *peer.get('extraSeats', [])]):
            require(seat not in rows, f'duplicate seat {seat}')
            bond = boot['seats'][seat]['bond']
            choices = {config.get('gateCFeeOutpoints', {}).get(str(seat), bond['feeFloatOutpoint'])}
            if databases:
                directory = databases / f'peer-{index}/misaka-testnet-12/palw-panel'
                if position:
                    directory /= f'drill-extra-seat-{position-1}'
                lineage = directory / 'palw-fee-outpoint'
                if lineage.is_file():
                    choices.update(lineage.read_text().splitlines())
            rows[seat] = (bond, choices)
    require(len(config['peers']) == 3 and set(rows) == set(range(8)), 'P200 requires three peers and eight distinct seats')
    return rows


def fence_readiness(schedule):
    by_name = {row['name']: row for row in schedule['fences']}
    result = {}
    for name in FENCES:
        row = by_name.get(name, {})
        deadline = row.get('activationDaa')
        if row.get('armed') is True:
            status = 'active'
        elif row.get('scheduled') is True and type(deadline) is int and deadline > schedule['nowDaa']:
            status = 'waiting-for-activation'
        elif row.get('scheduled') is True:
            status = 'scheduled-but-inactive'
        else:
            status = 'unscheduled' if row else 'unavailable'
        result[name] = dict(status=status, activationDaa=deadline, observedDaa=schedule['nowDaa'])
    return result


def admission_view(client, model, executor, seats, *, genesis_model=False):
    fences = fence_readiness(native_view(client, 'fence-schedule'))
    issues = [f'inactive fence: {name}' for name, row in fences.items() if row['status'] != 'active']
    allocation = native_view(client, 'model-allocation', model, optional=True)
    models = [m for m in allocation['models'] if m['model'] == model] if allocation else []
    if not genesis_model and not (allocation and allocation['engine'] and len(models) == 1 and models[0]['availableSompi'] > 0):
        issues.append('registered model allocation unavailable or exhausted')
    assignment = native_view(client, 'capital-assignment', executor)
    if not genesis_model and not any(x['model'] == model and int(x['amountSompi']) > 0 for x in assignment.get('effective') or []):
        issues.append('executor assignment to model is not effective')
    addresses = [bond['address'] for bond, _ in seats.values()]
    utxos = client.call('getUtxosByAddresses', dict(addresses=addresses))['entries']
    floats, operators = {}, {}
    for seat, (bond, candidates) in seats.items():
        response = client.call('getPalwBondDetail', dict(bond=bond['bondOutpoint']))
        if response.get('found'):
            view = json.loads(response['viewJson'])
            if view['status'] == 'active' and view['collateralSompi'] > 0:
                operators[seat] = view['operatorId']
        if seat not in operators:
            issues.append(f'seat {seat} bond inactive')
        outputs = []
        for entry in utxos:
            if entry['address'] != bond['address']:
                continue
            key = entry['outpoint']
            outpoint = f"{key['transactionId']}:{key['index']}"
            coin = entry['utxoEntry']
            if outpoint in candidates and not coin['isCoinbase'] and coin['amount'] > 0:
                outputs.append(dict(outpoint=outpoint, amount=coin['amount']))
        floats[seat] = sorted(outputs, key=lambda x:x['outpoint'])
        if not outputs:
            issues.append(f'seat {seat} fee UTXO unavailable')
    if len(set(operators.values())) != len(seats):
        issues.append('eight distinct active seat operators required')
    reference = price_probe(client, model, executor)
    return dict(issues=issues, fences=fences, referencePrice=dict(status=quote_status(reference), native=reference),
                seatOperators=operators, modelAllocation=models, assignment=assignment, feeOutputs=floats)


def claim_observation(client, expected, tip, claim):
    reply = read_claim_detail(client, claim)
    require(reply['available'], 'native claim view unavailable')
    detail = None
    if reply['found']:
        detail = json.loads(reply['viewJson'])
        if detail['tipBlock'] != tip:
            raise ContextMoved('claim selected tip changed')
        require(detail['claim']['claimId'] == claim, 'native detail names another claim')
    kernel = client.call('getPalwKernelClaim', dict(claimId=claim))
    encoded = kernel.get('diagnosticJson')
    diagnostic = None
    if encoded:
        diagnostic = json.loads(encoded)
        require(diagnostic['schema_version'] == 1 and diagnostic['claim'] == claim
                and diagnostic['genesis'] == expected['genesisHash']
                and diagnostic['config_id'] == expected['consensusParamsId'],
                'native diagnostic identity mismatch')
        if diagnostic['selected_parent'] != tip:
            raise ContextMoved('native diagnostic selected parent changed')
    vesting = client.call('getPalwRewardVesting', dict(bond='', payoutAddress='', claimId=claim,
                                                       limit=1, after='', execAfter=''))
    require(vesting['available'], 'native tip state root unavailable')
    if detail and vesting['native']['tipDaa'] != detail['tipDaa']:
        raise ContextMoved('claim and tip state read at different DAA')
    return detail, hash64(vesting['stateRoot']), diagnostic


def observe(config, databases=None, claim=None):
    boot = json.loads(Path(config['registration']['bootstrap']).read_bytes())
    expected = dict(genesisHash=boot['profile']['genesis'], consensusParamsId=boot['profile']['consensusParamsId'])
    producer = config['peers'][config['studio']['producerPeer']]['seat']
    executor = boot['seats'][producer]['bond']['bondOutpoint']
    fp = json.loads(Path(config['studio']['settings']).read_bytes())['node']['free_prompt']
    seats = funding_candidates(config, boot, databases)
    provider_issue = None
    if not claim:
        try:
            with closing(http.client.HTTPConnection('127.0.0.1', config['provider']['port'], timeout=5)) as provider:
                provider.request('GET', '/redemptions/index')
                if provider.getresponse().status != 200:
                    provider_issue = 'evidence provider index unavailable'
        except OSError as exc:
            provider_issue = f'evidence provider unavailable: {exc}'
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(host='127.0.0.1', port=p['json'], timeout=30))) for p in config['peers']]
        for attempt in range(5):
            try:
                points = [chain_identity(c, expected)[0] for c in clients]
                tip = points[0]['sink']
                if any(p['sink'] != tip or p['virtualDaaScore'] != points[0]['virtualDaaScore'] for p in points):
                    raise ContextMoved('three peers have different selected tips')
                if claim:
                    reads = [claim_observation(c, expected, tip, hash64(claim)) for c in clients]
                    rows = [r[0] for r in reads]
                else:
                    genesis_model = config['registration'].get('genesisClassId') == fp['tir_class_id']
                    rows = [admission_view(c, fp['tir_class_id'], executor, seats, genesis_model=genesis_model)
                            for c in clients]
                if any(c.call('getBlockDagInfo')['sink'] != tip for c in clients):
                    raise ContextMoved('selected tip changed during read')
                require(rows[1:] == rows[:-1], 'three native observations differ at the same tip')
                if claim:
                    roots = {r[1] for r in reads}
                    require(len(roots) == 1, 'applied PALW roots differ at a common selected tip')
                    return dict(genesis=expected['genesisHash'], sink=tip, daa=points[0]['virtualDaaScore'],
                                claim=claim, found=rows[0] is not None, stateRoot=roots.pop(), native=rows[0],
                                peers=[dict(port=p['json'], diagnostic=r[2], diagnosticAvailable=r[2] is not None)
                                       for p,r in zip(config['peers'],reads)])
                if provider_issue:
                    rows[0]['issues'].append(provider_issue)
                return dict(genesis=expected['genesisHash'], sink=tip, daa=points[0]['virtualDaaScore'],
                            peers=[p['json'] for p in config['peers']], native=rows[0])
            except ContextMoved:
                if attempt == 4:
                    raise
                time.sleep(.25)
