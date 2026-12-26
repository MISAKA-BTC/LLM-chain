"""Assemble four local v4 Holder requests from a pinned MSKPDV02 inspection.

Only public data enters this module. Native signature inspection, runtime
funding and archive admission are separate checks. No private keys or signing.
"""
from hashlib import blake2b, sha256
import struct

import testnet12_tb1_isolated_rules as isolated

tb = isolated.tb
require = isolated.require
# MSKPDV02: magic, u32 revision, two u64 cuts, economics digest, salt commitment.
PLAN_START = 8 + 4 + 2*8 + 32 + 64
PLAN_LEN = 64 + 4*2592 + 11*8
KEY_WIDTH = 2592
BOND_START = PLAN_START + PLAN_LEN + KEY_WIDTH
# Native CommonDutyKeyBinding with the longer proposal envelope.
BINDING_LIMIT = 8 + 64*3 + 68 + 1 + KEY_WIDTH + 3*64 + 2*4627 + 3*(KEY_WIDTH+4627) + 64 + 8 + 400


def roster(manifest, summary, materials):
    """Take owner and operator from each exact genesis bond, never from its proposed worker."""
    require(type(manifest) is bytes and manifest.startswith((b'MSKPDV02', b'MSKPDV09'))
            and summary['network'] == 'devnet-1' and summary['genesis'] != tb.GENESIS
            and summary['manifestSha256'] == sha256(manifest).hexdigest()
            and summary['bondCount'] == 8 and summary['shortCourtProfile'] is False
            and summary['capacityPolicy'] == tb.ADOPTED_STAGE_POLICY_ID, 'expected ordinary isolated MSKPDV02')
    require(len(materials) == 4 and all(type(i) is int and 0 <= i < 8 for i in materials),
            'expected exactly four distinct isolated bonds')
    seats, owners = [], {}
    for index in materials:
        offset = BOND_START + 2*KEY_WIDTH*index
        owner = manifest[offset:offset+KEY_WIDTH]
        operator = manifest[offset+KEY_WIDTH:offset+2*KEY_WIDTH]
        require(len(operator) == KEY_WIDTH and any(owner) and any(operator), 'incomplete genesis identity')
        owners[index] = blake2b(owner).hexdigest()
        op_id = blake2b(struct.pack('<Q', len(operator)) + operator,
                        key=b'misaka-palw/state-v2/operator-id/v1').hexdigest()
        seats.append(dict(index=index, transactionId=summary['premineTxid'], operator=op_id))
    seats.sort(key=lambda seat: seat['operator'])
    require(len(set(owners.values())) == 4 and len({s['operator'] for s in seats}) == 4, 'duplicated holder')
    return seats, owners


def trial_booking_budget(installed, successors):
    """Unsigned ROLE storage envelope for the six-transition private paid run.

    TB1EBK01 keeps previous owners, slots and fee inputs even after their last
    edge. TB1EBL03 also binds one transaction ID per retained input. Only the
    current service terms are replaced. Include the optional index and restart
    even on peers without the index. No live admission or authority is implied.
    """
    from testnet12_tb1_generation_candidate import MAXIMUM, booking_capacity, storage
    rules = installed['tb1Generation']['rules']
    if 'follow_plan' not in rules and 'edge_commitments' not in rules:
        return dict(maxCandidates=MAXIMUM, rolesIndexedFreeBytes=storage(MAXIMUM)['indexedFree'])
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['genesis'] == rules['genesis'] != tb.GENESIS and tb.uint(successors) == 6
            and rules.get('receipt_calendar') is True and rules.get('restart')
            and len(rules.get('edge_commitments', ())) == 3 and rules.get('follow_plan'),
            'missing six-transition private booking contract')
    # Match edge_contract/book/{persist,reopen}, storage_room and
    # qf1_terminal_court/edge_booking::projected_charge, before any signature.
    header = 8 + 9*8 + 3*4
    owner, slot, coin = 64+1+2*4, 11*8, 64+4
    service = (6+4+6+4+5*9)*8
    frame = (8+8*64+8) + (1+4+len(b'TB1/selected-book/v1')+4+4)
    owners = slots = coins = 0
    charges = []
    for generation in range(2, 8):
        # Four dealers per lane. Each owner has one additional stock slot.
        paid = generation in (5, 6)
        owners += 1 + int(paid)
        slots += 5 + 1 + (2*5 + 3 + 1 if paid else 0)
        coins += 4 + (8 if paid else 0)
        book = header + owners*owner + slots*slot + coins*coin
        terms = 1 + service + (64 + 2*service if paid else 0)
        grants = 8 + 2 + coins*64
        charges.append(frame + book + terms + grants)
    estimate = booking_capacity(max(charges))
    maximum = estimate['storageCeiling']
    require(maximum is not None and maximum >= 8, 'booking leaves insufficient room for the isolated roster')
    free = storage(maximum)['indexedFree']
    remaining = free - estimate['restartBytes'] - max(charges)
    require(remaining >= 0, 'insufficient successor booking storage')
    return dict(maxCandidates=maximum, rolesIndexedFreeBytes=free,
                bookingStorage=dict(chargesG2ThroughG7=charges, restartBytes=estimate['restartBytes'],
                                    remainingBytes=remaining, admissionVerified=False))


def prepare(manifest, before, after, predecessor, materials, proposal, role_terms, *, successors=3):
    """Return ordered unsigned requests. No file I/O or signer access."""
    seats, owners = roster(manifest, before, materials)
    generation = after['tb1Generation']
    rules = generation['rules']
    isolated.compare(before, rules, after)
    require(rules['genesis'] == before['genesis'] and rules['prior_params'] == before['consensusParamsId']
            and rules['prior_schedule'] == before['consensusScheduleId']
            and before['recoveryDaa'] < rules['activation_daa'] <= proposal['validFromDaa']
            and before['predecessorPlan'] == predecessor['predecessorPlan']
            and all(predecessor[k] == before[k] for k in ('network', 'genesis', 'manifestSha256', 'consensusParamsId',
                                                           'consensusScheduleId', 'recoveryDaa', 'capacityPolicy')),
            'different predecessor, activation or effective generation')
    expected_rules = dict(baseConsensusParamsId=predecessor['predecessorParamsId'],
                          initialRecoveryActivationDaa=before['recoveryDaa'], commonRolesActivationDaa=before['recoveryDaa'],
                          stagePolicyId=before['capacityPolicy'])
    require(proposal['ruleset'] == expected_rules and proposal['seats'] == seats, 'different roster or ruleset')
    origin = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    require(tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', origin).hex() == before['predecessorPlan'],
            'different plan')
    require(role_terms[:128] == tb.digest(proposal['suite'], 64) + tb.digest(generation['id'], 64)
            and len(role_terms) == 164 and tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', role_terms).hex()
            == proposal['rounds']['ROLE']['freezePolicy'], 'different ROLE commitment')
    start, end, evidence, exposure, maximum = struct.unpack('<4QI', role_terms[128:])
    require(start == proposal['serviceUntilExclusive'] and start < end < evidence
            and exposure == proposal['exposureSompi'] and maximum == proposal['maxCandidates']
            and maximum == trial_booking_budget(after, successors)['maxCandidates']
            and rules['daa_after_start'][-1][-1] <= end-start
            and proposal['rounds']['ROLE']['deadlineExclusiveDaa'] <= start,
            'inconsistent service, retained evidence or exposure')
    # Finite owner-signed authorization. Never alter an installed mandate.
    require(1 <= tb.uint(successors, 16) < 256, 'invalid v4 successor authority')
    service_end = tb.uint(end + (successors-1)*(end-start))
    evidence_end = tb.uint(evidence + (successors-1)*(end-start))
    require(evidence_end < 2**64-1 and tb.uint(exposure*successors), 'invalid aggregate exposure or evidence horizon')
    body = tb.body_for(proposal, struct.unpack_from('<Q', origin, 64+4*KEY_WIDTH+48)[0],
                       genesis=before['genesis'], predecessor=before['predecessorPlan'])
    bindings = tb.paid_devnet_successor_key_bindings(seats, [materials[s['index']] for s in seats], before['genesis'])
    bound = body + b''.join(tb.digest(row['keyCommitment'], 64) for row in bindings)
    require(len(bound) == 1708, 'unexpected bound request size')
    common = dict(version=4, genesis=before['genesis'], consensus_params=after['consensusParamsId'],
                  consensus_schedule=after['consensusScheduleId'], profile=before['capacityPolicy'],
                  initial_assignment=tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, body).hex(),
                  initial_authority=tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT, bound).hex(),
                  maximum_successor_generations=successors, maximum_bindings=successors, not_before_daa=proposal['validFromDaa'],
                  expires_daa=service_end, drain_until_daa=evidence_end, maximum_role_exposure_sompi=exposure,
                  maximum_signed_bytes=successors*BINDING_LIMIT, maximum_retained_bytes=2*successors*BINDING_LIMIT,
                  maximum_service_until_daa=service_end, maximum_evidence_until_daa=evidence_end)
    requests = {}
    for seat in seats:
        i = seat['index']
        material = materials[i]
        worker = blake2b(tb.digest(material['signingKeyHex'], KEY_WIDTH)).hexdigest()
        require(worker not in owners.values(), 'worker is also a bond owner')
        requests[i] = dict(common, owner=owners[i], worker=worker,
                           channels=[channel['commitment'] for channel in material['channels']])
    return requests


def candidate_requests(manifest, before, after, predecessor, materials, proposal, role_terms, *, successors=3):
    """Prepare eight isolated candidates without changing the four enrolled seats."""
    initial = {s['index'] for s in proposal['seats']}
    require(len(initial) == 4 and set(materials) == set(range(8)), 'incomplete candidate set')
    requests = prepare(manifest, before, after, predecessor,
                       {i: materials[i] for i in initial}, proposal, role_terms, successors=successors)
    owners = _candidate_owners(manifest, after, materials)
    template = next(iter(requests.values()))
    for i in sorted(set(materials) - initial):
        m = materials[i]
        requests[i] = dict(template, owner=owners[i], worker=blake2b(tb.digest(m['signingKeyHex'], KEY_WIDTH)).hexdigest(),
                           channels=[c['commitment'] for c in m['channels']])
    return requests


def _candidate_owners(manifest, summary, materials):
    groups = [materials] if len(materials) == 4 else [range(4), range(4, 8)]
    require(len(materials) == 4 or (set(materials) == set(range(8)) and all(type(i) is int for i in materials)),
            'expected four holders or all eight isolated candidates')
    owners, keys = {}, set()
    for group in groups:
        seats, batch = roster(manifest, summary, group)
        owners.update(batch)
        tb.paid_devnet_successor_key_bindings(seats, [materials[s['index']] for s in seats], summary['genesis'])
        for i in group:
            m = materials[i]
            for key in [m['signingKeyHex'], *(c['publicKeyHex'] for c in m['channels'])]:
                keys.add(blake2b(tb.digest(key, KEY_WIDTH)).hexdigest())
    require(len(set(owners.values())) == len(materials) and len(keys) == 4*len(materials)
            and keys.isdisjoint(owners.values()), 'reused owner or operational key')
    return owners


def local_settings(manifest, summary, materials, ports, *, total, live, payload):
    """Loopback transport and separate local archive roots. No spending authority."""
    _candidate_owners(manifest, summary, materials)
    require(set(ports) == set(materials) and len(set(ports.values())) == len(materials)
            and all(0 < tb.uint(port, 16) for port in ports.values()), 'distinct local Holder ports required')
    require(0 < tb.uint(live) <= min(128, tb.uint(total)) and total <= 4096 and tb.uint(payload)
            and 2*live*payload < 2**64, 'invalid managed archive limits')
    endpoints = {m['endpointKey']: f'127.0.0.1:{ports[i]}' for i, m in materials.items()}
    return {
        i: {
            'successor-peers.json': dict(listen=endpoints[m['endpointKey']], endpoints=endpoints.copy()),
            'managed-court-archives-v1.json': dict(
                version=1, genesis=summary['genesis'], maximum_total_claims=total, maximum_live_claims=live,
                maximum_payload_bytes_per_claim=payload, pairs=[dict(directory='archive', backup='backup')]),
        } for i, m in materials.items()
    }


def payer_request(manifest, installed, bond, duty, source, *, fee_cap, actions, bytes_per_action, split=None):
    """Build unsigned MSKPDV02 fee terms for one verified v4 Holder and its own fee float.

    The caller must check the same current UTXO on every observer and check other
    reservations. Neither draft authorizes spending before native admission.
    """
    require(type(bond) is int and 0 <= bond < 8 and manifest.startswith((b'MSKPDV02', b'MSKPDV09'))
            and sha256(manifest).hexdigest() == installed['manifestSha256']
            and installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['bondCount'] == 8 and installed['shortCourtProfile'] is False
            and installed['build']['privateIntegrationConfig'] is True, 'expected an isolated paid bond')
    terms = duty['terms']
    rules = installed['tb1Generation']
    require(duty['kind'] == 'duty-keys' and duty['signaturesVerified'] is True
            and terms['version'] == 4 and any(tb.digest(duty['authorityId'], 64))
            and terms['genesis'] == installed['genesis'] == rules['rules']['genesis']
            and rules['id'] == isolated.isolated_id(rules['rules'])
            and terms['profile'] == installed['capacityPolicy'] == tb.ADOPTED_STAGE_POLICY_ID
            and terms['consensus_params'] == installed['consensusParamsId']
            and terms['consensus_schedule'] == installed['consensusScheduleId']
            and 0 < tb.uint(rules['rules']['activation_daa']) <= tb.uint(terms['not_before_daa'])
            < tb.uint(terms['expires_daa']) <= tb.uint(terms['drain_until_daa']) < 2**64-1,
            'different isolated Holder authority')
    offset = BOND_START + 2*KEY_WIDTH*bond
    owner = manifest[offset:offset+KEY_WIDTH]
    require(len(owner) == KEY_WIDTH and any(owner) and blake2b(owner).hexdigest() == terms['owner'],
            'different bond owner')
    payer = blake2b(owner, key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    # bonded_genesis_utxos_on reserves 0..7 as collateral and 40 for the treasury.
    point = dict(transactionId=installed['premineTxid'], index=41+bond)
    coin = source['utxoEntry']
    amount = tb.uint(coin['amount'])
    require(any(tb.digest(point['transactionId'], 64)) and point == source['outpoint']
            and type(source['outpoint']['index']) is int and amount == 100*10**8
            and coin['isCoinbase'] is False and tb.uint(coin['blockDaaScore']) == 0
            and coin['scriptPublicKey'] == '000076c440'+payer+'88a6', 'different genesis fee float')
    require(1 < tb.uint(actions) <= 131072 and 0 < tb.uint(fee_cap)*actions < amount
            and 0 < tb.uint(bytes_per_action) and 5*bytes_per_action*actions < 2**64,
            'invalid lifetime fee or byte budget')
    roots = [point]
    token = 'resident-role-publication-v1.packet'
    if split is not None:
        if 'bindingChange' in split:
            source = before_split(source, terms, split, fee_cap)
        if 'edgeSponsorKeys' in split:
            from testnet12_tb1_edge_float import partition
            roots, amount, _ = partition(source, split, installed, fee_cap, actions)
        else:
            roots, amount = split_sources(source, split, fee_cap)
        require(fee_cap*actions < amount, 'seat source cannot cover the original action budget')
        amount = split['transaction']['outputs'][0]['value']
        token = 'isolated-role-split-v4.packet'
    row = dict(packet=token, outpoint='ordinary-policy', assignment=duty['authorityId'])
    fees = dict(genesis=terms['genesis'], maximum_fee_sompi=fee_cap, entries=[row])

    def string(value):
        raw = value.encode('ascii')
        return struct.pack('<I', len(raw)) + raw

    body = (tb.digest(terms['genesis'], 64) + struct.pack('<QI', fee_cap, 1)
            + tb.digest(row['assignment'], 64) + string(row['packet']) + string(row['outpoint']))
    fee_id = blake2b(b'MISAKA/autonomous-fee-plan/v1'+body).hexdigest()
    network = blake2b(struct.pack('<Q', 8) + b'devnet-1' + tb.digest(terms['genesis'], 64),
                      key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
    common = {k: terms[k] for k in ('genesis', 'consensus_params', 'consensus_schedule',
                                   'not_before_daa', 'expires_daa', 'drain_until_daa')}
    # A change output is usable only after the native policy has seen its confirmed parent.
    change = dict(maximum_depth=actions-1, maximum_outputs=actions-1, maximum_total_sompi=(actions-1)*amount)
    policy = dict(common, version=1, network=network, gc2_profile=None, fast_final_profile=None,
                  payer=payer, change_recipient=payer, fee_plan=fee_id, maximum_actions=actions,
                  maximum_fee_per_action_sompi=fee_cap, maximum_total_fees_sompi=fee_cap*actions,
                  maximum_reserved_input_sompi=amount*actions, maximum_signed_bytes=bytes_per_action*actions,
                  maximum_retry_bytes=5*bytes_per_action*actions, authorized_sources=roots,
                  service_income=None, confirmed_change=change)
    return fees, policy


def before_split(source, terms, split, fee_cap):
    prior = split['bindingChange']
    require(tb.uint(prior['virtualDaa']) <= tb.uint(split['virtualDaa']), 'binding change from future point')
    change, value = binding_change_source(source, terms, prior, fee_cap)
    return dict(outpoint=change, utxoEntry=dict(amount=value, scriptPublicKey=source['utxoEntry']['scriptPublicKey']))


def binding_change_source(source, terms, receipt, fee_cap):
    """Use only verified change of a previously accepted isolated TB1KEY02.

    Caller pins distinct peers, checks native tx inclusion, locks, reservations
    and mempool conflicts. A changed parent requires fresh reads.
    """
    from smol_admission_carriers import point
    record = receipt['payment']
    txid = record['transactionId']
    coin = source['utxoEntry']
    require(any(tb.digest(txid, 64)) and txid != source['outpoint']['transactionId']
            and record['fundingOutpoint'] == source['outpoint'] and len(record['transactions']) == 1
            and record['assignment'] == terms['initial_assignment'], 'wrong prior key payment')
    tx = record['transactions'][0]
    raw = bytes.fromhex(tx['payload'])
    require(len(raw) == 33964 and raw[:8] == b'TB1KEY02' and raw[72:136].hex() == terms['initial_assignment']
            and tx['subnetworkId'] == '4b'+'00'*19 and len(tx['inputs']) == len(tx['outputs']) == 1
            and tx['inputs'][0]['previousOutpoint'] == source['outpoint'], 'wrong binding carrier')
    change = dict(transactionId=txid, index=0)
    output = tx['outputs'][0]
    value = tb.uint(output['value'])
    require(0 < coin['amount']-value == tb.uint(record['feeSompi']) <= fee_cap
            and output['scriptPublicKey'] == coin['scriptPublicKey'], 'wrong binding fee or recipient')
    reads = receipt['reads']
    require(len(reads) == 4 and any(tb.digest(receipt['selected'], 64)), 'missing binding change observers')
    for r in reads:
        coins = r['outpoints']
        require(r['available'] is True and r['sink'] == receipt['selected']
                and tb.uint(r['virtualDaa']) == tb.uint(receipt['virtualDaa'])
                and [c['outpoint'] for c in coins] == [point(source['outpoint']), point(change)]
                and coins[0]['present'] is False, 'wrong binding change checkpoint')
        actual = coins[1]
        require(actual['present'] is True and actual['isCoinbase'] is False and tb.uint(actual['amount']) == value
                and terms['not_before_daa'] <= tb.uint(actual['blockDaaScore']) <= receipt['virtualDaa']
                and format(tb.uint(actual['scriptVersion'], 16), '04x')+actual['scriptHex'] == coin['scriptPublicKey']
                and coins == reads[0]['outpoints'], 'wrong or unavailable binding change')
    return change, value


def split_sources(source, split, fee_cap):
    """Inspect an accepted native self-split before issuing a new private mandate.

    Caller supplies the native transaction with its verified ID and the four
    pinned acceptance reads, including the spent input first. Check local
    reservation journals and pending spends separately before signing.
    """
    tx = split['transaction']
    txid = tx['verboseData']['transactionId']
    outputs = tx['outputs']
    total = source['utxoEntry']['amount']
    script = source['utxoEntry']['scriptPublicKey']
    require(any(tb.digest(txid, 64)) and txid != source['outpoint']['transactionId']
            and tx['subnetworkId'] == '00'*20 and tx['payload'] == ''
            and len(tx['inputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == source['outpoint']
            and 2 <= len(outputs) <= 64 and all(o['scriptPublicKey'] == script for o in outputs),
            'expected isolated fee float self-split')
    fee = total - sum(tb.uint(o['value']) for o in outputs)
    per, extra = divmod(total-fee, len(outputs))
    require(0 < fee <= fee_cap and per > 0 and [o['value'] for o in outputs] == [per+extra]+[per]*(len(outputs)-1),
            'unexpected split values or fee')
    return _split_reads(source, split), per


def _split_reads(source, split):
    from smol_admission_carriers import point
    tx, reads = split['transaction'], split['reads']
    txid, outputs = tx['verboseData']['transactionId'], tx['outputs']
    roots = [dict(transactionId=txid, index=i) for i in range(len(outputs))]
    require(len(reads) == 4 and any(tb.digest(split['selected'], 64)), 'missing private split observations')
    observed = []
    for r in reads:
        coins = r['outpoints']
        require(r['available'] is True and r['sink'] == split['selected']
                and tb.uint(r['virtualDaa']) == tb.uint(split['virtualDaa'])
                and [c['outpoint'] for c in coins] == [point(source['outpoint'])]+[point(p) for p in roots]
                and coins[0]['present'] is False, 'different split point or live original input')
        for output, coin in zip(outputs, coins[1:], strict=True):
            require(coin['present'] is True and coin['isCoinbase'] is False
                    and tb.uint(coin['amount']) == output['value']
                    and tb.uint(coin['blockDaaScore']) <= split['virtualDaa']
                    and format(tb.uint(coin['scriptVersion'], 16), '04x')+coin['scriptHex'] == output['scriptPublicKey'],
                    'unavailable or mismatched split output')
        observed.append(coins)
    require(observed.count(observed[0]) == 4, 'split outputs differ across private peers')
    return roots


def intact_premine(manifest, installed, rows):
    """Check the entire unspent private genesis allocation before the first payment.

    Do not use this predicate to decide whether to replay a payment. After any
    accepted spending the original outpoints must be reconciled with receipts.
    """
    require(type(manifest) is bytes and manifest.startswith((b'MSKPDV02', b'MSKPDV09'))
            and installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['build']['privateIntegrationConfig'] is True and installed['shortCourtProfile'] is False
            and installed['bondCount'] == 8 and sha256(manifest).hexdigest() == installed['manifestSha256']
            and len(rows) == 17, 'not an intact isolated eight-bond allocation')
    txid = blake2b(sha256(manifest).digest(), key=b'misaka/paid-devnet-1/premine').hexdigest()
    require(txid == installed['premineTxid'], 'unexpected isolated genesis transaction')

    def script(offset):
        key = manifest[offset:offset+KEY_WIDTH]
        require(len(key) == KEY_WIDTH and any(key), 'missing isolated genesis owner')
        return '000076c440'+blake2b(key, key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'

    treasury = script(BOND_START-KEY_WIDTH)
    collateral, allowance = 93_906_321_001_040, 100*10**8
    expected = {i: (collateral, treasury) for i in range(8)}
    expected[40] = (10**18-8*(collateral+allowance), treasury)
    expected.update({41+i: (allowance, script(BOND_START+2*i*KEY_WIDTH)) for i in range(8)})
    checked = {}
    for row in rows:
        coin, point = row['utxoEntry'], row['outpoint']
        index = tb.uint(point['index'], 32)
        require(point['transactionId'] == txid and index in expected and index not in checked
                and coin['isCoinbase'] is False and tb.uint(coin['blockDaaScore']) == 0
                and (tb.uint(coin['amount']), coin['scriptPublicKey']) == expected[index],
                'missing, repeated, spent or changed genesis output')
        checked[index] = coin
    allocation = [[i, checked[i]['amount'], checked[i]['scriptPublicKey']] for i in sorted(checked)]
    return dict(genesis=installed['genesis'], count=len(checked), totalSompi=sum(v['amount'] for v in checked.values()),
                allocationSha256=sha256(isolated.canonical(allocation)).hexdigest())


def _preview_balance(manifest, installed, entries, split_history):
    if split_history is None:
        return intact_premine(manifest, installed, entries)
    original, receipts, children, seats, caps = split_history
    held = [dict(transactionId=installed['premineTxid'], index=41+tb.uint(seat['index'])) for seat in seats]
    require(set(receipts) == {f"split-{seat['index']}" for seat in seats}, 'need all four selected splits')
    # No recovery or key registration is permitted in the pre-admission balance.
    return reconcile_initial_rewards(manifest, installed, original, entries, receipts, children, seats, held,
                                     split_mode=True, **caps)


def _observe_cut(peers, manifest, installed, inspect):
    """Bracket one domain-specific read with the same four import/selection guards."""
    from concurrent.futures import ThreadPoolExecutor
    from paid_devnet_resume import read_view
    require(len(peers) == 4 and len({id(p) for p in peers}) == 4 and installed['network'] == 'devnet-1'
            and installed['genesis'] != tb.GENESIS and installed['build']['privateIntegrationConfig'] is True
            and installed['manifestSha256'] == sha256(manifest).hexdigest() and manifest.startswith((b'MSKPDV02', b'MSKPDV09')),
            'expected four private observers on one isolated manifest')
    plan = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    require(tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', plan).hex() == installed['predecessorPlan'],
            'different isolated bootstrap plan')

    def pin(peer):
        s = peer.call('getPalwNodeStatus', {})
        require(s['genesisHash'] == installed['genesis'] and s['consensusParamsId'] == installed['consensusParamsId']
                and s['consensusScheduleId'] == installed['consensusScheduleId'] and s['importSessionAvailable'] is True
                and s['pruningImportStable'] is True, 'wrong isolated profile or import in progress')
        info = peer.call('getInfo', {})
        require(info['p2pId'] and info['isSynced'] is True, 'unsynced observer')
        dag = peer.call('getBlockDagInfo', {})
        return info['p2pId'], s['importSessionEpoch'], dag['sink'], sorted(dag['virtualParentHashes']), dag['virtualDaaScore']

    def sample(peer):
        before = pin(peer)
        view = read_view(peer, 'tb1-committee', plan.hex())
        require(view['network'] == 'devnet-1' and view['timingInput'] == 'verified_plan'
                and view['selectedTip'] == before[2] and view['tb1BootstrapPlanId'] == installed['predecessorPlan'],
                'committee and selection differ')
        allocation = inspect(peer, dict(selected=before[2], virtualDaa=before[4]))
        require(before == pin(peer), 'observer changed during inspection')
        return before, view, allocation

    with ThreadPoolExecutor(4) as pool:
        rows = list(pool.map(sample, peers))
        require(len({r[0][0] for r in rows}) == 4 and all(
            r[0][2:] == rows[0][0][2:] and r[1:] == rows[0][1:] for r in rows),
            'duplicate observer or different isolated selection')
        require(list(pool.map(pin, peers)) == [r[0] for r in rows], 'fleet changed after inspection')
    point, view, data = rows[0]
    # Preserve identity and import epochs across the entire preview, including
    # a restart that returns to the same tip and parent set.
    sessions = sha256(isolated.canonical([row[0][:2] for row in rows])).hexdigest()
    return dict(matchingPeers=4, observerSessionsSha256=sessions, selected=point[2], virtualParents=point[3],
                virtualDaa=point[4]), view, data


def observe_unspent(peers, manifest, installed, addresses, *, split_history=None):
    """Pin four independent devnet reads around the UTXO index and verified TB1 plan."""
    require(len(addresses) == len(set(addresses)) == 9 and all(a.startswith('misakadev:') for a in addresses),
            'expected nine distinct devnet addresses')

    def inspect(peer, _):
        data = peer.call('getUtxosByAddresses', {'addresses': addresses})
        return _preview_balance(manifest, installed, data['entries'], split_history)

    cut, view, balance = _observe_cut(peers, manifest, installed, inspect)
    return dict(cut, daa=view['nowDaa'], blue=view['selectedTipBlueScore'], allocation=balance,
                preparation=view['bootstrapPreparation']['state'], recovery=view['initialRecovery']['state'],
                signingAuthorized=False, submitted=False)


def review_initial(peers, manifest, before, installed, predecessor, materials, proposal, role_terms,
                   duties, addresses, pay_address, *, split_history=None, successors=3):
    """Review a live candidate at four peers. No hypothetical clock or signing fallback."""
    from concurrent.futures import ThreadPoolExecutor
    from paid_devnet_resume import read_view

    # Reconstruct from the reviewed plan, never infer or widen scope from a signer.
    # Existing finite callers keep their original three-successor contract.
    requests = prepare(manifest, before, installed, predecessor, materials, proposal, role_terms,
                       successors=successors)
    require(set(duties) == set(requests) and pay_address in addresses, 'different seats or funding address')
    for i, request in requests.items():
        inspection = duties[i]
        require(inspection['kind'] == 'duty-keys' and inspection['signaturesVerified'] is True
                and isolated.canonical(inspection['terms']) == isolated.canonical(request)
                and any(tb.digest(inspection['authorityId'], 64)), 'unverified or different Holder mandate')
    require(len({v['authorityId'] for v in duties.values()}) == 4, 'repeated Holder authority')
    plan = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    body = tb.body_for(proposal, struct.unpack_from('<Q', plan, 64+4*KEY_WIDTH+48)[0],
                       genesis=before['genesis'], predecessor=before['predecessorPlan'])
    bindings = tb.paid_devnet_successor_key_bindings(proposal['seats'], [materials[i] for i in requests], before['genesis'])
    packet = body + b''.join(tb.digest(row['keyCommitment'], 64) for row in bindings)
    expected = tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT, packet).hex()
    require(all(row['initial_authority'] == expected for row in requests.values()), 'different key-bound assignment')
    if split_history is not None:
        require(split_history[3] == proposal['seats'], 'different split roster')
    first = observe_unspent(peers, manifest, installed, addresses, split_history=split_history)
    require(first['recovery'] == first['preparation'] == 'absent', 'initial recovery is unavailable or already used')
    require(proposal['validFromDaa'] <= tb.uint(first['virtualDaa']) < proposal['deadlineExclusiveDaa'],
            'candidate outside the original admission interval')
    tip = first['selected']

    def review(peer):
        outputs = peer.call('getUtxosByAddresses', {'addresses': addresses})['entries']
        require(_preview_balance(manifest, installed, outputs, split_history) == first['allocation'], 'fee allocation changed')
        checked = check_fee_sources(peer, first, outputs, split_history=split_history)
        anchor = read_view(peer, 'tb1-recovery-anchor', tip+'/'+proposal['stableAnchor'])
        require(anchor['point'] == tip and anchor['anchor'] == proposal['stableAnchor']
                and anchor['stable'] is True, 'recovery anchor not stable')
        native = tb.review_selected_assignment(peer, packet, plan, b'', pay_address=pay_address,
                                               network='devnet-1', genesis=before['genesis'])
        require(native['point'] == tip and native['daa'] == first['daa'] and native['assignment'] == expected
                and native['candidateClock'][0] == first['virtualDaa'] and native['candidateClock'][1] > first['blue']
                and native['lifecycleSlotClear'] is True, 'different native recovery candidate')
        return dict(anchor=anchor, native=native, checkedFeeSources=checked)

    with ThreadPoolExecutor(4) as pool:
        reviews = list(pool.map(review, peers))
    require(all(review == reviews[0] for review in reviews)
            and first == observe_unspent(peers, manifest, installed, addresses, split_history=split_history), 'candidate changed during review')
    return dict(first, **reviews[0], status='UNSIGNED_ISOLATED_PREVIEW', nativeAdmissionConfirmed=False)


def check_fee_sources(peer, snapshot, rows, *, split_history=None):
    """Check all non-collateral MSKPDV02 outputs at this cut, without reserving them."""
    if split_history is None:
        candidates = sorted((r for r in rows if r['outpoint']['index'] >= 40), key=lambda r: r['outpoint']['index'])
        require([r['outpoint']['index'] for r in candidates] == list(range(40, 49)), 'wrong private float indices')
    else:
        # Caller has matched the entire index with _preview_balance at this cut.
        _, receipts, _, seats, _ = split_history
        children = {r['transactionId'] for r in receipts.values()}
        candidates = [r for r in rows if r['utxoEntry']['isCoinbase'] is False
                      and (r['outpoint']['index'] >= 40 or r['outpoint']['transactionId'] in children)]
        require(len(children) == len(seats) == 4 and len(candidates) == 69
                and all({r['outpoint']['index'] for r in candidates if r['outpoint']['transactionId'] == txid}
                        == set(range(16)) for txid in children), 'wrong private split outputs')
    require(len({r['address'] for r in candidates}) == 9
            and all(r['address'].startswith('misakadev:') for r in candidates), 'wrong private fee candidates')
    return _check_inputs(peer, snapshot, candidates, split_history is None)


def _check_inputs(peer, snapshot, candidates, premine):
    from smol_admission_carriers import point
    from testnet12_registrant_observation import index

    sources = [point(r['outpoint']) for r in candidates]
    require(len(set(sources)) == len(sources), 'duplicate fee source')
    locks = peer.call('getPalwProducerFacts', dict(classId='', bondTransactionId='', bondIndex=0, withBond=False))
    require(locks['available'] is True and locks['chainPoint'] == snapshot['selected'], 'fee locks changed')
    observed = []
    for offset in range(0, len(sources), 64):
        batch = sources[offset:offset+64]
        coins = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=batch))
        require(coins['available'] is True and coins['sink'] == snapshot['selected']
                and coins['virtualDaa'] == snapshot['virtualDaa'] and len(coins['outpoints']) == len(batch),
                'fee source selection changed')
        observed.extend(coins['outpoints'])
    indexes = {}
    for row, coin in zip(candidates, observed, strict=True):
        expected, key = row['utxoEntry'], point(row['outpoint'])
        require(coin['outpoint'] == key and coin['present'] is True and coin['isCoinbase'] is False
                and tb.uint(coin['amount']) == expected['amount']
                and tb.uint(coin['blockDaaScore']) == (0 if premine else expected['blockDaaScore'])
                and coin['blockDaaScore'] <= snapshot['virtualDaa']
                and format(tb.uint(coin['scriptVersion'], 16), '04x')+coin['scriptHex'] == expected['scriptPublicKey'],
                'fee output differs from acceptance view')
        require(key not in locks['lockedBondOutpoints']
                and peer.call('getStakeBond', dict(bondOutpoint=key))['available'] is False, 'locked fee output')
        account = row['address'], expected['scriptPublicKey']
        if account not in indexes:
            indexes[account] = index(peer, *account)
        listed, spent = indexes[account]
        require(listed.get(key) == expected and key not in spent, 'changed fee index or pending spend')
    return len(sources)


def initial_payments(manifest, installed, rows, seats, reserved, *, recovery_cap, binding_cap):
    """Separate the five private admission inputs from all ongoing duty reservations.

    Only for an untouched MSKPDV02 allocation. Caps are ceilings, not quotes.
    The caller separately authenticates the four signed mandates and live preview.
    """
    intact_premine(manifest, installed, rows)
    bonds = [tb.uint(s['index'], 32) for s in seats]
    require(len(bonds) == len(set(bonds)) == 4 and max(bonds) < 8
            and all(s['transactionId'] == installed['premineTxid'] for s in seats),
            'expected four distinct private genesis bonds')
    held = {41+i for i in bonds}
    require(len(reserved) == 4 and all(p['transactionId'] == installed['premineTxid'] for p in reserved)
            and {tb.uint(p['index'], 32) for p in reserved} == held, 'unexpected duty funding reservations')
    funds = {r['outpoint']['index']: r['utxoEntry'] for r in rows}
    # Allocate the other four floats deterministically by bond, independent of seat order.
    assigned = dict(zip(sorted(bonds), sorted(set(range(41, 49))-held), strict=True))
    plan = {}
    for action, index, cap in [('recovery', 40, recovery_cap),
                               *((f'bond-{bond}', assigned[bond], binding_cap) for bond in bonds)]:
        coin = funds[index]
        require(0 < tb.uint(cap) < coin['amount'], 'fee cap must preserve change')
        plan[action] = dict(point=dict(transactionId=installed['premineTxid'], index=index),
                            output=dict(value=coin['amount'], scriptPublicKey=coin['scriptPublicKey']),
                            accepting_daa=0, fee_cap=cap)
    return plan


def reconcile_initial(manifest, installed, original, current, receipts, seats, reserved, *, recovery_cap, binding_cap, split_mode=False):
    """Match the private genesis balances to independently confirmed initial payments.

    The caller must supply the exact retained transactions with their selected-chain
    acceptance DAAs. In split mode the four native splits precede recovery.
    This accounting check alone never authorizes a payment or retry.
    """
    baseline = intact_premine(manifest, installed, original)
    plan = initial_payments(manifest, installed, original, seats, reserved, recovery_cap=recovery_cap, binding_cap=binding_cap)
    require(type(split_mode) is bool, 'invalid isolated funding mode')
    split_inputs = {f"split-{s['index']}": 41+s['index'] for s in seats} if split_mode else {}
    admission = set(receipts) & set(plan)
    processed = set(receipts) & set(split_inputs)
    require(set(receipts) == admission | processed and len(current) == len(original)+15*len(processed)
            and (not admission or ('recovery' in admission and processed == set(split_inputs))),
            'incomplete allocation or unexpected payment')
    expected = {(installed['premineTxid'], r['outpoint']['index']): r['utxoEntry'] for r in original}
    spent, txids, fees = set(), set(), {}
    for action in processed:
        receipt = receipts[action]
        source = installed['premineTxid'], split_inputs[action]
        txid, tx = receipt['transactionId'], receipt['transaction']
        daa = tb.uint(receipt['acceptingDaa'])
        entry = expected.pop(source)
        require(any(tb.digest(txid, 64)) and txid == txid.lower() and txid not in txids
                and txid != installed['premineTxid'] and daa > 0
                and (not admission or daa <= tb.uint(receipts['recovery']['acceptingDaa']))
                and tx['subnetworkId'] == '00'*20 and tx['payload'] == ''
                and len(tx['inputs']) == 1 and len(tx['outputs']) == 16
                and tx['inputs'][0]['previousOutpoint'] == dict(transactionId=source[0], index=source[1]),
                'unexpected isolated split transaction')
        for index, output in enumerate(tx['outputs']):
            require(output['scriptPublicKey'] == entry['scriptPublicKey'] and tb.uint(output['value']) == 624937500,
                    'split recipient or amount changed')
            expected[txid, index] = dict(entry, amount=output['value'], blockDaaScore=daa)
        spent.add(source)
        txids.add(txid)
        fees[action] = 10**6
    for action in admission:
        receipt = receipts[action]
        row = plan[action]
        source = row['point']['transactionId'], tb.uint(row['point']['index'], 32)
        txid, tx = receipt['transactionId'], receipt['transaction']
        require(source in expected and source not in spent and source[0] == installed['premineTxid']
                and (source[1] == 40 if action == 'recovery' else 41 <= source[1] <= 48)
                and any(tb.digest(txid, 64)) and txid == txid.lower() and txid not in txids
                and txid != installed['premineTxid'], 'duplicate, collateral or unrelated payment')
        entry = expected.pop(source)
        tag = b'TB1RCV03' if action == 'recovery' else b'TB1KEY02'
        require(bytes.fromhex(tx['payload']).startswith(tag) and tx['subnetworkId'] == '4b'+'00'*19 and len(tx['inputs']) == len(tx['outputs']) == 1
                and isolated.canonical(tx['inputs'][0]['previousOutpoint']) == isolated.canonical(row['point'])
                and row['output']['value'] == entry['amount']
                and tx['outputs'][0]['scriptPublicKey'] == row['output']['scriptPublicKey'] == entry['scriptPublicKey'],
                'wrong transaction, input or change recipient')
        amount = tb.uint(tx['outputs'][0]['value'])
        fee = entry['amount']-amount
        daa = tb.uint(receipt['acceptingDaa'])
        require(amount and 0 < fee <= tb.uint(row['fee_cap']) and daa > 0, 'fee or change outside approved terms')
        spent.add(source)
        txids.add(txid)
        fees[action] = fee
        expected[txid, 0] = dict(entry, amount=amount, blockDaaScore=daa)
    for row in current:
        key = row['outpoint']['transactionId'], tb.uint(row['outpoint']['index'], 32)
        require(key in expected and isolated.canonical(row['utxoEntry']) == isolated.canonical(expected.pop(key)),
                'missing, repeated or changed balance after payment')
    total = sum(r['utxoEntry']['amount'] for r in current)
    require(not expected and total+sum(fees.values()) == baseline['totalSompi'], 'unaccounted balance')
    return dict(payments=len(fees), feesSompi=fees, totalSompi=total)


def reconcile_initial_rewards(manifest, installed, original, current, receipts, children, seats, reserved,
                              *, recovery_cap, binding_cap, split_mode=False):
    """Account for the worker outputs in the private one-carrier, one-child trial.

    The caller authenticates each retained transaction and selected inclusion block.
    Match its immediate coinbase-only child and the complete address index here.
    """
    ordinary = [r for r in current if r['utxoEntry']['isCoinbase'] is False]
    totals = reconcile_initial(manifest, installed, original, ordinary, receipts, seats, reserved,
                               recovery_cap=recovery_cap, binding_cap=binding_cap, split_mode=split_mode)
    require(set(children) == set(receipts) and len(current) == len(ordinary)+len(children),
            'unexpected reward count or missing block')
    treasury, = (r['utxoEntry']['scriptPublicKey'] for r in original if r['outpoint']['index'] == 40)
    rewards, ids, parents = {}, set(), set()
    for action, child in children.items():
        data, txs = child['verboseData'], child['transactions']
        parent = receipts[action]['inclusionBlock']
        require(data['isChainBlock'] is True and data['hash'] == child['header']['hash']
                and any(tb.digest(parent, 64)) and data['selectedParentHash'] == parent and parent not in parents
                and child['header']['daaScore'] == receipts[action]['acceptingDaa']
                and len(txs) == len(data['transactionIds']) == 1 and txs[0]['subnetworkId'] == '01'+'00'*19
                and txs[0]['inputs'] == [] and len(txs[0]['outputs']) == 1, 'wrong private acceptance child')
        txid = data['transactionIds'][0]
        require(any(tb.digest(txid, 64)) and txid not in ids, 'repeated reward')
        payment = txs[0]['outputs'][0]
        fee = totals['feesSompi'][action]
        amount = fee-fee//10
        # The child's coinbase enters the UTXO set at the next acceptance
        # point. Supply its independently pinned accepting header or virtual DAA.
        carrier_daa = tb.uint(receipts[action]['acceptingDaa'])
        reward_daa = tb.uint(receipts[action].get('rewardAcceptingDaa', carrier_daa))
        require(reward_daa >= carrier_daa, 'coinbase acceptance precedes the carrier')
        expected = dict(amount=amount, scriptPublicKey=treasury, isCoinbase=True, blockDaaScore=reward_daa)
        matches = [r for r in current if r['outpoint']['transactionId'] == txid]
        require(len(matches) == 1 and tb.uint(matches[0]['outpoint']['index'], 32) == 0
                and isolated.canonical(matches[0]['utxoEntry']) == isolated.canonical(expected)
                and payment['scriptPublicKey'] == treasury and tb.uint(payment['value']) == amount,
                'worker output differs from child, fee split or address index')
        ids.add(txid)
        parents.add(parent)
        rewards[action] = amount
    return dict(totals, workerCoinbaseSompi=rewards, indexedSompi=totals['totalSompi']+sum(rewards.values()))


def verified_fee_roots(installed, policy, selected_utxos, virtual_daa, split):
    """Resolve already verified payer terms to their exact genesis bond and split roots."""
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['genesis'] != tb.GENESIS and installed['shortCourtProfile'] is False
            and all(installed[k] == policy[p] for k, p in (
                ('genesis', 'genesis'), ('consensusParamsId', 'consensus_params'), ('consensusScheduleId', 'consensus_schedule')))
            and policy['version'] == 1 and policy['service_income'] is None
            and policy['payer'] == policy['change_recipient'], 'expected verified isolated payer')
    roots = policy['authorized_sources']
    if split is None:
        require(len(roots) == 1, 'split funding requires the original split observations')
        root, values = roots[0], [100*10**8]
    else:
        tx = split['transaction']
        require(len(tx['inputs']) == 1, 'wrong split input count')
        root = tx['inputs'][0]['previousOutpoint']
        source = dict(outpoint=root, utxoEntry=dict(amount=100*10**8, scriptPublicKey='000076c440'+policy['payer']+'88a6'))
        if 'bindingChange' in split:
            prior = split['bindingChange']['payment']
            source['outpoint'] = prior['fundingOutpoint']
            source = before_split(source, dict(initial_assignment=prior['assignment'], not_before_daa=policy['not_before_daa']),
                                  split, policy['maximum_fee_per_action_sompi'])
            require(source['outpoint'] == root and all(s['outpoint'] != prior['fundingOutpoint'] for s in selected_utxos),
                    'different split input or original still live')
            root = prior['fundingOutpoint']
        if 'edgeSponsorKeys' in split:
            from testnet12_tb1_edge_float import partition
            expected, _, _ = partition(source, split, installed, policy['maximum_fee_per_action_sompi'], policy['maximum_actions'])
        else:
            expected, _ = split_sources(source, split, policy['maximum_fee_per_action_sompi'])
        require(roots == expected and tb.uint(split['virtualDaa']) <= tb.uint(virtual_daa),
                'different signed split roots or future split')
        values = [o['value'] for o in tx['outputs'][:len(expected)]]
    require(root['transactionId'] == installed['premineTxid'] and tb.uint(root['index']) in range(41, 49),
            'not an isolated operating float')
    return root, roots, values


def inspect_reserved_float(installed, policy, reservations, changes, selected_utxos, virtual_daa, *, split=None, uncertain_intents=None,
                           selected_journal=None):
    """Read one isolated ordinary payer's closed journals and selected UTXOs.

    Inputs are the already verified payer_request terms, contiguous native
    Reservation and Candidate records in journal order, and the full pinned
    address index. This diagnoses a stalled source. Never unlock, sign or
    infer that an unselected signed transaction is safe to replace.
    """
    root, roots, values = verified_fee_roots(installed, policy, selected_utxos, virtual_daa, split)
    limit = policy['confirmed_change']
    # A held descendant also needs the original payments on the selected branch.
    receipts = None
    if selected_journal is not None:
        from testnet12_tb1_ledger_capture import SelectedPayments
        chain, sink, originals = selected_journal
        receipts = SelectedPayments(installed, chain, sink, originals)
        require(chain.daa(sink) <= tb.uint(virtual_daa), 'ledger beyond selected balance')
    held = {}
    # Without receipts, only the original shared root diagnostic is available.
    # The closed journal reader supplies the exact retained action -> intent
    # digest. Never create a change candidate or release this reservation.
    uncertain = {} if uncertain_intents is None else dict(uncertain_intents)
    require((not uncertain or split is not None)
            and len(reservations) == len(changes)+len(uncertain) <= min(policy['maximum_actions'], limit['maximum_outputs']),
            'incomplete or excessive payer journals')
    reserve = struct.Struct('<64s64sI64sIBQQQ64sQQ')
    change = struct.Struct('<64sIQ64s64sI')
    points = {(tb.digest(r['transactionId'], 64), tb.uint(r['index'])): (i, 0, values[i]) for i, r in enumerate(roots)}
    spent = set()
    candidates = {}
    for raw in changes:
        require(len(raw) == change.size, 'wrong change record width')
        output = change.unpack(raw)
        require(output[3] not in candidates, 'duplicate change action')
        candidates[output[3]] = output
    actions = set()
    fees = inputs = signed = total_change = 0
    for raw in reservations:
        require(len(raw) == reserve.size, 'unexpected journal record width')
        action, binding, count, source, index, kind, fee, amount, size, tip, _, daa = reserve.unpack(raw)
        point = source, index
        require(point in points and point not in spent and (action in candidates) != (action in uncertain), 'unknown or reused fee input')
        branch, depth, original = points[point]
        require(any(action) and action not in actions and any(binding) and any(tip) and count == 1 and kind == 0
                and amount == original and size > 0
                and policy['not_before_daa'] <= daa < policy['expires_daa']
                and 0 < fee <= policy['maximum_fee_per_action_sompi'], 'different ordinary reservation')
        spent.add(point)
        if receipts is not None:
            require(chain.daa(tip.hex()) <= daa <= virtual_daa, 'reservation outside selected history')
            receipts.check(action, point, tip, amount, '000076c440'+policy['payer']+'88a6', candidates.get(action))
        if action in uncertain:
            require(((branch > 0 and depth == 0) or (receipts is not None and depth > 0))
                    and uncertain[action] == binding and amount > fee, 'unverified uncertain input or intent')
            held[branch] = point, amount, fee, depth
        else:
            dest, slot, value, origin, intent, level = candidates[action]
            require((origin, intent, level) == (action, binding, depth+1) and level <= limit['maximum_depth'] and slot == 0
                    and any(dest) and (dest, slot) not in points and value == amount-fee > 0,
                    'different confirmed change lineage')
            points[dest, slot] = branch, level, value
            total_change += value
        actions.add(action)
        fees += fee
        inputs += amount
        signed += size
    require(fees <= policy['maximum_total_fees_sompi'] and signed <= policy['maximum_signed_bytes']
            and inputs <= policy['maximum_reserved_input_sompi'] and total_change <= limit['maximum_total_sompi'],
            'payer budget exceeded')
    live = {}
    for row in selected_utxos:
        key = row['outpoint']
        observed = tb.digest(key['transactionId'], 64), tb.uint(key['index'])
        if split is not None:
            require(key != root and key != split['transaction']['inputs'][0]['previousOutpoint'], 'live original input alongside split descendants')
        if observed not in points:
            continue
        branch, depth, value = points[observed]
        coin = row['utxoEntry']
        require(branch not in live and coin['isCoinbase'] is False and tb.uint(coin['amount']) == value
                and coin['scriptPublicKey'] == '000076c440'+policy['payer']+'88a6'
                and tb.uint(coin['blockDaaScore']) <= tb.uint(virtual_daa), 'different or duplicate selected payer output')
        live[branch] = observed, depth
    require(len(live) == len(roots), 'missing selected payer output')
    report = dict(bond=root['index']-41, reservations=len(actions), reservedFeesSompi=fees,
                  selectedInputReserved=live[0][0] in spent, selectedDepth=live[0][1])
    if uncertain:
        require(all(live[i] == (p, depth) for i, (p, _, _, depth) in held.items()),
                'uncertain source not selected')
        report['uncertainSharedReservations'] = sum(i != 0 for i in held)
    if receipts is not None:
        report.update(receipts.finish(), heldInputSompi=sum(v[1] for v in held.values()),
                      heldFeesSompi=sum(v[2] for v in held.values()), heldChangeInputs=sum(v[3] > 0 for v in held.values()))
    if split is not None:
        report['sharedInputsReserved'] = sum(live[i][0] in spent for i in range(1, len(roots)))
    return report


def role_ready_funding_bound(installed, seats, journals, selected_utxos, virtual_daa, *, splits=None, uncertain_by_bond=None):
    """Optimistic limit before any ROLE Ready reservations, for v4 individual funding.

    Use the verified four duty/payer bindings and one pinned UTXO index. A
    journal is (policy, reservations, changes) in native order. A prior signed
    spend blocks its input even after a reorg. Assume immediate confirmation
    and ignore future competition, fees and transport when bounding new work.
    This never authorizes payment or establishes that Ready will succeed.
    """
    now = tb.uint(virtual_daa)
    bonds = [tb.uint(s['index']) for s in seats]
    require(len(bonds) == len(set(bonds)) == 4 and all(i < 8 for i in bonds)
            and all(s['transactionId'] == installed['premineTxid'] for s in seats)
            and all(type(k) is int for k in journals) and set(bonds) == set(journals),
            'different or missing isolated ROLE seats')
    if splits is not None:
        require(all(type(k) is int for k in splits) and set(splits) == set(bonds)
                and len({tb.digest(s['transaction']['verboseData']['transactionId'], 64) for s in splits.values()}) == 4,
                'missing or reused split')
    gaps = {} if uncertain_by_bond is None else uncertain_by_bond
    require(all(type(k) is int and k in bonds for k in gaps), 'unknown uncertain payer')
    capacities = []
    for bond in bonds:
        policy, reservations, changes = journals[bond]
        report = inspect_reserved_float(installed, policy, reservations, changes, selected_utxos, now,
                                        split=None if splits is None else splits[bond], uncertain_intents=gaps.get(bond))
        require(report['bond'] == bond, 'payer journal belongs to another bond')
        # Last payment may consume an output without authorizing another change.
        room = min(policy['maximum_actions'] - report['reservations'],
                   1 + policy['confirmed_change']['maximum_depth'] - report['selectedDepth'],
                   1 + policy['confirmed_change']['maximum_outputs'] - report['reservations'])
        if (report['selectedInputReserved'] or not policy['not_before_daa'] <= now < policy['expires_daa']
                or report['reservedFeesSompi'] >= policy['maximum_total_fees_sompi']):
            room = 0
        capacities.append(room)
    # Each of three qualified dealers needs three different seats. A seat
    # cannot supply a second signature for the same dealer.
    bound = sum(min(3, room) for room in capacities)
    return dict(bonds=bonds, newActionsUpperBound=capacities, usableReadyUpperBound=bound,
                requiredReady=9, insufficientForFreshRoleReady=bound < 9)


def successor_coverage(manifest, summary, generation, court_rows, configured):
    """Compare authenticated ROLE rows with provisioned owner identities.

    The caller verifies the parent state commitment first. Coverage of the
    frozen pool can be inspected before selection. Never filter the lottery.
    """
    ref = tb.digest(generation['roleRound'], 64)
    frozen = court_rows[b'TB1CRF01' + ref]
    offset = 5*64 + 1 + 2*64 + 4*8 + 4
    require(frozen[128:192] == ref and len(frozen) >= offset + 4, 'different frozen round')
    count = int.from_bytes(frozen[offset:offset+4], 'little')
    require(4 <= count <= 8 and len(frozen) == offset + 4 + 132*count, 'invalid frozen roster')
    candidates = [frozen[i:i+132] for i in range(offset+4, len(frozen), 132)]
    bonds = [int.from_bytes(row[128:], 'little') for row in candidates]
    require(len(set(bonds)) == count and sorted(candidates) == candidates
            and len({row[:64] for row in candidates}) == count, 'noncanonical ROLE candidates')
    identities = {}
    for i in range(0, 8, 4):
        seats, _ = roster(manifest, summary, range(i, i+4))
        identities.update({seat['index']: seat['operator'] for seat in seats})
    require(all(type(i) is int and identities.get(i) == op and i in identities for i, op in configured.items()),
            'wrong configured operator')
    require(all(row[:64].hex() == identities.get(i) and row[64:128].hex() == summary['premineTxid']
                for i, row in zip(bonds, candidates)), 'different frozen operator or bond')
    raw = court_rows.get(b'TB1CRA01' + ref)
    successor = generation['successor']
    require((raw is None) == (successor is None), 'different selected ROLE state')
    selected = None
    if raw is not None:
        require(len(raw) == 784 and raw[:64].hex() == successor['resultBlock']
                and raw[128:192] == ref and raw[192:256].hex() == successor['assignment'],
                'different ROLE result')
        rows = [raw[i:i+132] for i in range(256, len(raw), 132)]
        require(len(set(rows)) == 4 and all(r in candidates for r in rows), 'invalid selected seats')
        selected = [int.from_bytes(r[128:], 'little') for r in rows]
    return dict(frozenBonds=bonds, unconfiguredCandidates=sorted(set(bonds)-configured.keys()),
                selectedBonds=selected, unconfiguredSelected=None if selected is None else
                sorted(set(selected)-configured.keys()), signingAuthorized=False)


def continuation_requests(installed, candidates, *, pending_actions, pending_input, protected_input,
                          fleet_actions, fleet_input, successors=6):
    """Prepare additional restrictions using native inspected mandates for all eight candidates.

    This draft cannot authorize a renewal. Each child's lifetime spending remains
    charged to the same payer policy. Aggregate limits use the sum of all eight
    ceilings even though only four seats participate in a given assignment.
    """
    require(installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['build']['privateIntegrationConfig'] is True and installed['shortCourtProfile'] is False
            and installed['bondCount'] == 8 and set(candidates) == set(range(8))
            and all(type(k) is int for k in candidates), 'expected complete isolated roster')
    require(6 <= tb.uint(successors, 16) < 256 and 2 <= tb.uint(pending_actions, 32)
            and 0 < tb.uint(protected_input) < tb.uint(pending_input)
            and 8*pending_actions <= tb.uint(fleet_actions) and 8*pending_input <= tb.uint(fleet_input),
            'insufficient fleet reservation limits or handover horizon')
    drafts = {}
    used, payers, duties, workers, owners, lineage = set(), set(), set(), set(), set(), set()
    for i in range(8):
        item = candidates[i]
        duty, op, fees = (item[k] for k in ('duty-keys', 'operation-policy', 'common-fees'))
        for kind, record in item.items():
            require(kind in ('duty-keys', 'operation-policy', 'common-fees') and record['kind'] == kind
                    and record['signaturesVerified'] is (kind != 'common-fees')
                    and any(tb.digest(record['authorityId'], 64)), 'missing inspected authority')
        d, p, f = duty['terms'], op['terms'], fees['terms']
        require(d['version'] == 4 and p['version'] == 1 and d['genesis'] == p['genesis'] == f['genesis'] == installed['genesis']
                and d['consensus_params'] == p['consensus_params'] == installed['consensusParamsId']
                and d['consensus_schedule'] == p['consensus_schedule'] == installed['consensusScheduleId']
                and p['fee_plan'] == fees['authorityId'] and p['payer'] == p['change_recipient']
                and f['entries'] == [dict(packet='isolated-role-split-v4.packet', outpoint='ordinary-policy',
                                         assignment=duty['authorityId'])], 'mixed duty or payer plans')
        require(successors <= tb.uint(d['maximum_bindings'], 16) <= tb.uint(d['maximum_successor_generations'], 16)
                and d['maximum_signed_bytes'] >= successors*BINDING_LIMIT
                and d['maximum_retained_bytes'] >= 2*successors*BINDING_LIMIT
                and pending_actions <= tb.uint(p['maximum_actions']) and pending_input <= tb.uint(p['maximum_reserved_input_sompi'])
                and p['confirmed_change'] is not None and p['service_income'] is None, 'inadequate parent mandate')
        roots = p['authorized_sources']
        txid = roots[0]['transactionId'] if roots else None
        require(3 <= len(roots) <= 64 and any(tb.digest(txid, 64)) and txid != installed['premineTxid']
                and txid not in used and roots == [dict(transactionId=txid, index=j) for j in range(len(roots))],
                'duplicate or invalid split roots')
        used.add(txid)
        payers.add(tb.digest(p['payer'], 64))
        duties.add(duty['authorityId'])
        workers.add(tb.digest(d['worker'], 64))
        owners.add(tb.digest(d['owner'], 64))
        lineage.add((d['initial_assignment'], d['initial_authority']))
        start = max(tb.uint(d['not_before_daa']), tb.uint(p['not_before_daa']))
        end = min(tb.uint(d['expires_daa']), tb.uint(p['expires_daa']))
        require(start < end and end >= tb.uint(d['maximum_service_until_daa'])
                and p['drain_until_daa'] >= d['maximum_evidence_until_daa'], 'payer does not cover duty horizon')
        drafts[i] = dict(version=1, genesis=p['genesis'], payer=p['payer'], operation_policy=op['authorityId'],
                         duty_policy=duty['authorityId'], not_before_daa=start, expires_daa=end,
                         maximum_pending_actions=pending_actions, maximum_pending_input_sompi=pending_input,
                         protected_input_sompi=protected_input)
    require(len(lineage) == 1 and len(payers) == len(duties) == len(workers) == len(owners) == 8
            and workers.isdisjoint(owners), 'different lineage or overlapping candidate identities')
    return drafts


def trial_316_actions(successors):
    """Worst case per candidate through the last requested handover, including the next KEY and start."""
    require(6 <= tb.uint(successors, 16) < 256, 'invalid isolated handover horizon')
    # Full 48/16/16/16 split per purpose across four seats, plus up to
    # three shared releases and HCR on one seat at each rotation.
    return dict(seat=successors*3*((48+16+16+16)//4), shared=successors*4, successor=successors*2)


def check_316_horizon(origin, successors, duty):
    """Match the exact finite mandate, including service and evidence for the final successor."""
    end = tb.uint(tb.uint(origin) + (tb.uint(successors, 16)+1)*316)
    require(duty['maximum_successor_generations'] == duty['maximum_bindings'] == successors
            and duty['not_before_daa'] == origin
            and duty['maximum_service_until_daa'] == duty['expires_daa'] == end
            and duty['maximum_evidence_until_daa'] == duty['drain_until_daa'] == tb.uint(end+144),
            'different 316 trial authority horizon')


def unsigned_seven(manifest, before, after, predecessor, materials, template, trial, *, blue):
    """Original seven-generation preview, including preparation of G7."""
    return unsigned_horizon(manifest, before, after, predecessor, materials, template, trial, blue=blue, successors=6)


def unsigned_horizon(manifest, before, after, predecessor, materials, template, trial, *, blue, successors):
    """Rebuild a fresh private opening. Never import the search identity or edit a signed packet."""
    rules = after['tb1Generation']['rules']
    require(isolated.reproduce(before, sha256(manifest).hexdigest(), trial, after) == rules,
            'different isolated successor schedule')
    daa, service = tb.uint(template['validFromDaa']), tb.uint(trial['service'])
    require(template['deadlineExclusiveDaa'] == daa+16 and template['serviceFromDaa'] == daa+16
            and tb.uint(blue) and 6 <= tb.uint(successors, 16) < 256
            and tb.uint(daa+service*(successors+1)+144) < 2**64-1, 'invalid isolated opening')
    role = tb.digest(template['suite'], 64) + tb.digest(isolated.isolated_id(rules), 64) + struct.pack(
        '<4QI', daa+service, daa+2*service, daa+2*service+144, template['exposureSompi'], template['maxCandidates'])
    check_trial_windows(trial, rules)
    rounds = {}
    for name, cuts, (lo, hi) in zip(isolated.gen.PURPOSES, trial['initial'], trial['windows'], strict=True):
        policy = (tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', role).hex()
                  if name == 'ROLE' else template['rounds'][name]['freezePolicy'])
        rounds[name] = dict(vssAndFreezeBlue=[tb.uint(blue+tb.uint(c)) for c in cuts],
                            releaseFromDaa=daa+tb.uint(lo), deadlineExclusiveDaa=daa+tb.uint(hi), freezePolicy=policy)
    proposal = dict(template, rounds=rounds, serviceUntilExclusive=daa+service, evidenceUntilExclusive=daa+service+144)
    requests = candidate_requests(manifest, before, after, predecessor, materials, proposal, role, successors=successors)
    return proposal, role, requests


def check_trial_windows(trial, rules):
    # Only the exact offset-163 calendar has a seven-DAA successor PANEL.
    # Never infer a waiver from a width, filename or runtime flag alone.
    digest = sha256(isolated.canonical(trial)).hexdigest()
    continuity = digest == '5b5009ed973b6b81483008a4d7ebe81d1bad181bd4e99f32d1213a4282879fb1'
    # Bind the complete private schedule, including Blue offsets, before using it.
    paid = (rules.get('receipt_calendar') is True and rules.get('follow_plan')
            and len(rules.get('edge_commitments', ())) == 3 and rules.get('activation_daa') == 141
            and rules.get('daa_after_start') == trial['successor_windows']
            and rules.get('blue_after_result') == trial['successor']
            and (continuity or digest in {
                # Retain the prior agreement for existing duties and replay.
                'e2a47eaf818cff4f7507ca0b4afb8248205806f64461a3566c715245b5dfcf8e',
                '549ecfa5a7d03ef2c4bebbf133b2f3c8fed7ee9b3a7e42c99f3c0dc6f78a86ca',
            }))
    baseline = isolated.gen.preview.window_rounds()
    for index, windows in enumerate((trial['windows'], trial['successor_windows'])):
        for name, (lo, hi) in zip(isolated.gen.PURPOSES, windows, strict=True):
            ref = baseline[name]
            width = ref['deadlineExclusiveDaa'] - ref['releaseFromDaa']
            if paid and index == 1:
                if name == 'EXEC':
                    width = 6
                elif name == 'PANEL' and continuity:
                    width = 7
            require(tb.uint(hi) <= ref['deadlineExclusiveDaa'] and hi-tb.uint(lo) == width, 'changed trial windows')
