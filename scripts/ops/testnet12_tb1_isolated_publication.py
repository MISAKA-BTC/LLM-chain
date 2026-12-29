"""Read-only checks on funded isolated VSS and Ready observations.

A template match is not selected acceptance. The caller supplies the native
verified assignment, seats, schedule, selected phase cuts and confirmed inputs.
No private keys or RPC submissions.
"""
from hashlib import sha3_512
import struct

from testnet12_tb1_isolated_holders import isolated, require, tb

PURPOSES = ('EXEC', 'PANEL', 'ROLE')


def inspect_publication(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap):
    require(tb.uint(generation['generation']) == 1, 'expected selected private initial duties')
    return _inspect(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap)


def inspect_split_publication(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa,
                              policy, split, selected_utxos):
    """Check a first-generation packet spending an authorized split root.

    Use the Holder's previously verified operation terms, its accepted split
    with four pinned reads, and the pre-spend address index. No inference
    about descendants, signature validity or selected acceptance is made.
    """
    from testnet12_tb1_isolated_holders import verified_fee_roots
    require(tb.uint(generation['generation']) == 1 and split is not None
            and tb.uint(policy['not_before_daa']) <= tb.uint(daa) < tb.uint(policy['expires_daa']),
            'wrong generation, payment period or missing split')
    root, roots, values = verified_fee_roots(installed, policy, selected_utxos, daa, split)
    bond = root['index'] - 41
    require(bond in confirmed_by_bond, 'different split owner')
    source = confirmed_by_bond[bond]
    point, entry = source['outpoint'], source['utxoEntry']
    index = tb.uint(point['index'], 32)
    require(index < len(roots) and isolated.canonical(roots[index]) == isolated.canonical(point)
            and entry['amount'] == values[index]
            and entry['scriptPublicKey'] == '000076c440'+policy['payer']+'88a6'
            and entry['blockDaaScore'] == split['reads'][0]['outpoints'][index+1]['blockDaaScore']
            and tb.uint(entry['blockDaaScore']) > 0, 'different authorized split output')
    matches = [coin for coin in selected_utxos if coin['outpoint'] == point]
    require(len(matches) == 1 and isolated.canonical(matches[0]) == isolated.canonical(source)
            and all(coin['outpoint'] != root and coin['outpoint'] != split['transaction']['inputs'][0]['previousOutpoint']
                    for coin in selected_utxos), 'split input still live or output not uniquely confirmed')
    return _inspect(installed, generation, proposal, transaction, {bond: source}, cuts, blue, daa,
                    policy['maximum_fee_per_action_sompi'], split_point=point)


def inspect_role_change_publication(installed, generation, proposal, transaction, cuts, blue, daa, policy, split,
                                    selected_utxos, parent_transaction, parent_cuts, parent_blue, parent_daa,
                                    parent_receipt):
    """Trace a ROLE Ready to the accepted change of one split-funded EXEC or PANEL Ready.

    Supply the original pre-spend split index and the parent's Fleet.receipts
    transaction row. The caller pins both block headers, cuts and fleet records
    to one selection and checks unique spends and ROLE acceptance separately.
    """
    import testnet12_selected_carrier as carrier

    for tx in (parent_transaction, transaction):
        meta = tx['verboseData']
        require(len(tx['inputs']) == len(tx['outputs']) == 1 and tx['inputs'][0]['signatureScript']
                and any(tb.digest(meta['blockHash'], 64))
                and carrier.transaction_hash(tx, identifier=True) == meta['transactionId']
                and carrier.transaction_hash(tx) == meta['hash'], 'different signed Ready body')

    meta = parent_transaction['verboseData']
    parent_id = meta['transactionId']
    require(isinstance(parent_receipt, dict) and parent_receipt.get('state') == 'Accepted'
            and isinstance(parent_receipt.get('receipt'), dict), 'missing selected acceptance for parent Ready')
    receipt = parent_receipt['receipt']
    require(parent_receipt['transactionId'] == receipt['transactionId'] == parent_id
            and parent_receipt['signedHash'] == receipt['signedHash'] == meta['hash']
            and receipt['parent'] == meta['blockHash'] and receipt['sources'] == [meta['blockHash']]
            and meta['blockHash'] != transaction['verboseData']['blockHash']
            and any(tb.digest(receipt['acceptingBlock'], 64)) and receipt['acceptingBlock'] != receipt['parent']
            and any(tb.digest(receipt['acceptedRoot'], 64)) and tb.uint(receipt['acceptedCount']) > 0
            and tb.uint(parent_blue) < tb.uint(blue)
            and tb.uint(parent_daa) <= tb.uint(receipt['acceptingDaa']) <= tb.uint(daa),
            'wrong Ready parent or missing selected acceptance')

    source = parent_transaction['inputs'][0]['previousOutpoint']
    matches = [coin for coin in selected_utxos if coin['outpoint'] == source]
    require(split is not None and len(matches) == 1, 'missing or duplicate parent split input')
    original = (split['bindingChange']['payment']['fundingOutpoint'] if 'bindingChange' in split
                else split['transaction']['inputs'][0]['previousOutpoint'])
    bond = tb.uint(original['index'], 32) - 41
    prior = inspect_split_publication(installed, generation, proposal, parent_transaction, {bond: matches[0]},
                                      parent_cuts, parent_blue, parent_daa, policy, split, selected_utxos)
    require(prior['phase'] == 3 and prior['purpose'] in ('EXEC', 'PANEL'), 'expected an earlier service Ready')
    limit = policy.get('confirmed_change')
    require(tb.uint(policy['not_before_daa']) <= daa < tb.uint(policy['expires_daa'])
            and limit is not None and tb.uint(limit['maximum_depth']) >= 1 and tb.uint(limit['maximum_outputs']) >= 1
            and prior['changeSompi'] <= tb.uint(limit['maximum_total_sompi']), 'change outside payer authority')

    # Reconstruct only the accepted output, without assuming a fresh UTXO read.
    output = parent_transaction['outputs'][0]
    change = dict(outpoint=dict(transactionId=parent_id, index=0),
                  utxoEntry=dict(amount=output['value'], scriptPublicKey=output['scriptPublicKey'],
                                 blockDaaScore=receipt['acceptingDaa'], isCoinbase=False))
    result = inspect_publication(installed, generation, proposal, transaction, {bond: change}, cuts, blue, daa,
                                 policy['maximum_fee_per_action_sompi'])
    require(result['purpose'] == 'ROLE' and result['phase'] == 3 and result['seat'] == prior['seat'],
            'expected ROLE Ready from the same Holder')
    return dict(result, parentTransactionId=parent_id, parentPurpose=prior['purpose'], parentFeeSompi=prior['feeSompi'])


def _inspect(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap, *, split_point=None):
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['shortCourtProfile'] is False and installed['genesis'] != tb.GENESIS
            and installed['tb1Generation']['rules']['genesis'] == installed['genesis']
            and tb.uint(generation['keysRegistered']) == 4
            and generation['stage'] == 'AwaitingRoleFreeze', 'expected selected private initial duties')
    assignment = tb.digest(generation['assignment'], 64)
    require(any(assignment) and any(tb.digest(generation['authority'], 64)), 'empty assignment or authority')
    require(transaction['subnetworkId'] == '4b'+'00'*19
            and len(transaction['inputs']) == len(transaction['outputs']) == 1, 'expected one funded lifecycle carrier')
    raw = bytes.fromhex(transaction['payload'])
    if raw[:8] == b'TB1VSP03' and len(raw) >= 145+4627:
        phase = raw[144]
        require(phase < 3 and len(raw) == 145+4627+(136, 268, 0)[phase], 'unexpected public VSS phase or length')
        ref, cut = raw[8:72], raw[72:136]
        dealer, seat = struct.unpack_from('>II', raw, 136)
        if phase < 2:
            slot, = struct.unpack_from('>I', raw, 145)
            require(slot < 4 and (slot != seat if phase == 0 else dealer == seat), 'wrong complaint or reveal')
    elif raw[:8] == b'TB1RDY03' and len(raw) == 8+204+4627 and raw[8:12] == struct.pack('>I', 64):
        phase, ref, cut = 3, raw[12:76], raw[148:212]
        dealer, seat = struct.unpack_from('>II', raw, 76)
    else:
        raise ValueError('expected common Ready or public VSS packet')
    require(dealer < 4 and seat < 4, 'unknown dealer or Holder')
    rounds = {sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+assignment+struct.pack('<Q', i)).digest(): p
              for i, p in enumerate(PURPOSES)}
    require(ref in rounds, 'different assignment round')
    purpose = rounds[ref]
    schedule = proposal['rounds'][purpose]
    scores = schedule['vssAndFreezeBlue']
    limit = schedule['releaseFromDaa']
    if purpose != 'ROLE':
        limit = min(limit, proposal['rounds']['EXEC']['releaseFromDaa'])
    require(scores[phase] < tb.uint(blue) <= scores[phase+1] and tb.uint(daa) < limit
            and any(cut) and cuts.get(scores[phase]) == cut.hex(), 'different selected cut or expired phase')
    bond = proposal['seats'][seat]
    require(bond['index'] in confirmed_by_bond, 'missing confirmed source for this Holder')
    source = confirmed_by_bond[bond['index']]
    entry, point = source['utxoEntry'], source['outpoint']
    output = transaction['outputs'][0]
    require(bond['transactionId'] == installed['premineTxid'] and tb.uint(bond['index'], 32) < 8
            and isolated.canonical(point) == isolated.canonical(transaction['inputs'][0]['previousOutpoint'])
            and entry['isCoinbase'] is False and tb.uint(entry['blockDaaScore']) <= daa
            and output['scriptPublicKey'] == entry['scriptPublicKey'], 'wrong source or change')
    if split_point is not None:
        require(point == split_point and point['transactionId'] != installed['premineTxid'], 'wrong split input')
    elif point['transactionId'] == installed['premineTxid']:
        require(tb.uint(point['index'], 32) == 41+bond['index'], 'wrong reserved Holder input')
    else:
        require(any(tb.digest(point['transactionId'], 64)) and tb.uint(point['index'], 32) == 0
                and entry['blockDaaScore'] > 0, 'invalid confirmed change')
    amount = tb.uint(output['value'])
    fee = tb.uint(entry['amount'])-amount
    require(amount and 0 < fee <= tb.uint(fee_cap), 'wrong publication fee')
    return dict(purpose=purpose, phase=phase, dealer=dealer, seat=seat, bond=bond['index'],
                feeSompi=fee, cut=cut.hex(), changeSompi=amount)


def check_ready_cut(views, generation, proposal, purpose, selected, cuts):
    """Recount an isolated four-peer Ready observation. Never infer joint PREPARED."""
    require(tb.uint(generation['generation']) == 1, 'wrong initial duty')
    return _check_ready(views, generation, proposal, purpose, selected, cuts)


def _check_ready(views, generation, proposal, purpose, selected, cuts):
    require(len(views) == 4 and all(isolated.canonical(v) == isolated.canonical(views[0]) for v in views),
            'different Ready observations')
    require(purpose in PURPOSES
            and tb.uint(generation['keysRegistered']) == 4, 'wrong initial duty')
    assignment = tb.digest(generation['assignment'], 64)
    ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+assignment
                   +struct.pack('<Q', PURPOSES.index(purpose))).hexdigest()
    row = views[0]
    scores = proposal['rounds'][purpose]['vssAndFreezeBlue']
    require(any(assignment) and any(tb.digest(selected, 64)) and row['selectedTip'] == selected
            and row['purpose'] == purpose and row['roundRef'] == ref
            and any(tb.digest(row['readyCut'], 64)) and row['readyCut'] == cuts.get(scores[4])
            and len(row['dealers']) == 4, 'different Ready round or selected cut')
    qualified, counts = [], []
    for i, dealer in enumerate(row['dealers']):
        seats = [tb.uint(h, 32) for h in dealer['readyHolders']]
        require(tb.uint(dealer['dealer'], 32) == i and seats == sorted(set(seats))
                and all(h < 4 for h in seats), 'unexpected dealer or duplicate Ready seat')
        end = dealer['vssEnd']
        require(not seats or end is not None, 'counted a Ready seat without its VSS end')
        if end is not None:
            require(any(tb.digest(end['anchor'], 64)) and end['anchor'] == cuts.get(scores[3])
                    and any(tb.digest(end['transcriptRoot'], 64)), 'wrong VSS end')
        counts.append(len(seats))
        if len(seats) >= 3:
            qualified.append(i)
    require(isolated.canonical(qualified) == isolated.canonical(row['qualifiedDealers'])
            and row['dealerQuorumMet'] is (len(qualified) >= 3), 'inconsistent Ready quorum')
    return dict(purpose=purpose, readyHolders=counts, qualifiedDealers=qualified,
                dealerQuorumMet=len(qualified) >= 3, jointPreparationConfirmed=False)


def _observe(peers, manifest, installed, generation, proposal, purpose, joint_txid, *, history=None):
    """Pin native Ready reads to a single selected point and four stable imports."""
    from concurrent.futures import ThreadPoolExecutor
    from hashlib import sha256
    from paid_devnet_resume import read_view
    from testnet12_tb1_isolated_holders import PLAN_START, PLAN_LEN, KEY_WIDTH

    require(len(peers) == len({id(peer) for peer in peers}) == 4 and purpose in PURPOSES
            and installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['build']['privateIntegrationConfig'] is True and installed['shortCourtProfile'] is False
            and manifest.startswith((b'MSKPDV02', b'MSKPDV09', b'MSKPDW02', b'MSKPDW09')) and sha256(manifest).hexdigest() == installed['manifestSha256'],
            'expected four private observers on the installed manifest')
    plan = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    require(len(plan) == PLAN_LEN and tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', plan).hex()
            == installed['predecessorPlan'], 'wrong isolated bootstrap')
    if history is None:
        require(tb.uint(generation['generation']) == 1, 'missing selected handover')
        old_release, = struct.unpack_from('<Q', plan, 64+4*KEY_WIDTH+48)
        body = tb.body_for(proposal, old_release, genesis=installed['genesis'], predecessor=installed['predecessorPlan'])
        require(tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, body).hex() == generation['assignment'],
                'schedule differs from the original assignment')
    else:
        proposal = successor_proposal(manifest, installed, generation, history)
    purposes = (purpose,) if joint_txid is None else ('EXEC', 'PANEL')
    if joint_txid is not None:
        require(any(tb.digest(joint_txid, 64)), 'empty joint transaction ID')

    def pin(peer):
        status = peer.call('getPalwNodeStatus', {})
        info = peer.call('getInfo', {})
        dag = peer.call('getBlockDagInfo', {})
        require(info['p2pId'] and info['isSynced'] is True and status['importSessionAvailable'] is True
                and status['pruningImportStable'] is True and status['genesisHash'] == installed['genesis']
                and status['consensusParamsId'] == installed['consensusParamsId']
                and status['consensusScheduleId'] == installed['consensusScheduleId'], 'wrong or unstable observer')
        return info['p2pId'], status['importSessionEpoch'], dag['sink'], sorted(dag['virtualParentHashes']), dag['virtualDaaScore']

    def sample(peer):
        first = pin(peer)
        committee = read_view(peer, 'tb1-committee', plan.hex())
        active = committee['currentGeneration']
        require(committee['network'] == 'devnet-1' and committee['timingInput'] == 'verified_plan'
                and committee['tb1BootstrapPlanId'] == installed['predecessorPlan']
                and committee['selectedTip'] == first[2] and all(committee['selectedTipBlueScore'] >= proposal['rounds'][p]['vssAndFreezeBlue'][4] for p in purposes)
                and all(active[k] == generation[k] for k in ('assignment', 'authority', 'generation', 'keysRegistered')),
                'different generation or Ready cut not yet reached')
        if history is not None:
            for record in history['records']:
                block = peer.call('getBlock', dict(hash=record['selectedBlock'], includeTransactions=True))['block']
                header, meta = block['header'], block['verboseData']
                require(meta['isChainBlock'] is True and header['hash'] == record['selectedBlock']
                        and header['blueScore'] == record['blue'] and header['daaScore'] == record['daa']
                        and meta['transactionIds'][1:] == [record['txid']] and len(block['transactions']) == 2
                        and block['transactions'][1]['payload'] == record['payload'], 'handover history changed')
        rounds = {p: ready(peer, p) for p in purposes}
        joint = None
        if joint_txid is not None:
            response = read_view(peer, 'tb1-successor-joint-ready', first[2])
            require(response['point'] == first[2] and response['jointReady'] is not None, 'joint Ready not selected')
            joint = response['jointReady']
            block = peer.call('getBlock', dict(hash=joint['block'], includeTransactions=True))['block']
            check_joint_body(block, joint, generation, proposal, joint_txid)
        require(first == pin(peer), 'observer changed during Ready scan')
        return first, committee, rounds, joint

    def ready(peer, purpose):
        scores = proposal['rounds'][purpose]['vssAndFreezeBlue']
        view = read_view(peer, 'tb1-successor-ready', purpose+'/selected')
        anchors = {d['vssEnd']['anchor'] for d in view['dealers'] if d['vssEnd'] is not None}
        require(len(anchors) <= 1, 'inconsistent VSS anchors')
        cuts = {scores[4]: view['readyCut']}
        if anchors:
            cuts[scores[3]] = anchors.pop()
        for blue, block in cuts.items():
            require(any(tb.digest(block, 64)), 'empty cut')
            data = peer.call('getBlock', dict(hash=block, includeTransactions=False))['block']
            require(data['verboseData']['isChainBlock'] is True
                    and data['verboseData']['hash'] == data['header']['hash'] == block
                    and data['header']['blueScore'] == blue, 'cut absent from selected history')
        return view, cuts

    with ThreadPoolExecutor(4) as pool:
        samples = list(pool.map(sample, peers))
        require(len({s[0][0] for s in samples}) == 4 and all(
            s[0][2:] == samples[0][0][2:] and s[1:] == samples[0][1:] for s in samples),
            'duplicate observer or different committee, selection or round')
        require(list(pool.map(pin, peers)) == [s[0] for s in samples], 'fleet changed after Ready scan')
    pin_data, committee, rounds, joint = samples[0]
    common = dict(matchingPeers=4, selected=pin_data[2], blue=committee['selectedTipBlueScore'], daa=committee['nowDaa'])
    reports = {}
    for p, (report, cuts) in rounds.items():
        result = _check_ready([s[2][p][0] for s in samples], generation, proposal, p, pin_data[2], cuts)
        if joint is not None:
            require(result['dealerQuorumMet'], 'one service lacks quorum')
            check_retained_round(joint[p.lower()], report)
        reports[p] = dict(result, readyCut=report['readyCut'], roundRef=report['roundRef'])
    if joint is None:
        return dict(common, **reports[purpose])
    return dict(common, rounds=reports, jointPreparationConfirmed=True, jointBlock=joint['block'], transactionId=joint_txid)


def observe_ready(peers, manifest, installed, generation, proposal, purpose):
    return _observe(peers, manifest, installed, generation, proposal, purpose, None)


def observe_joint(peers, manifest, installed, generation, proposal, transaction_id):
    require(transaction_id is not None, 'expected the retained joint payment')
    return _observe(peers, manifest, installed, generation, proposal, 'EXEC', transaction_id)


def check_retained_round(retained, report):
    """Compare all retained VSS ends and masks, including unqualified dealers."""
    masks, ends = [], []
    for dealer in report['dealers']:
        masks.append(sum(1 << i for i in dealer['readyHolders']))
        end = dealer['vssEnd']
        ends.append(None if end is None else [end['transcriptRoot'], end['anchor']])
    expected = dict(round=report['roundRef'], cut=report['readyCut'], holderMasks=masks, ends=ends)
    require(isolated.canonical(retained) == isolated.canonical(expected), 'retained Ready differs from selected evidence')


def check_joint_body(block, joint, generation, proposal, transaction_id):
    header, meta = block['header'], block['verboseData']
    require(meta['isChainBlock'] is True and header['hash'] == meta['hash'] == joint['block']
            and meta['selectedParentHash'] == joint['parent'] and joint['plan'] == generation['assignment'],
            'joint receipt differs from selected assignment or block')
    rounds = proposal['rounds']
    require(max(rounds[p]['vssAndFreezeBlue'][4] for p in ('EXEC','PANEL')) < tb.uint(header['blueScore'])
            < rounds['EXEC']['vssAndFreezeBlue'][5] and tb.uint(header['daaScore']) < rounds['EXEC']['releaseFromDaa'],
            'joint receipt outside original window')
    controls = [(txid, tx['payload']) for txid, tx in zip(meta['transactionIds'], block['transactions'], strict=True)
                if tx['subnetworkId'] == '4b'+'00'*19]
    require(controls == [(transaction_id, b'TB1JRD02'.hex()+generation['assignment'])], 'different joint Ready payment')


def check_joint_templates(receipt, generation, templates):
    """Require four fresh single-parent templates after observe_joint at a fixed private cut.

    Comparing transaction IDs misses independent payer signatures for one
    assignment. Keep the pool intact for reorg and inspect every carrier.
    """
    selected = receipt['selected']
    assignment = tb.digest(generation['assignment'], 64)
    require(receipt['jointPreparationConfirmed'] is True and receipt['matchingPeers'] == 4
            and len(templates) == 4 and any(tb.digest(selected, 64)) and any(assignment),
            'missing joint observation or private templates')
    for i, purpose in enumerate(('EXEC', 'PANEL')):
        expected = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+assignment+struct.pack('<Q', i)).hexdigest()
        require(receipt['rounds'][purpose]['roundRef'] == expected, 'joint receipt belongs to another assignment')
    for tpl in templates:
        header = tpl['block']['header']
        require(tpl['isSynced'] is True and header['parentsByLevel'][0] == [selected]
                and tb.uint(header['blueScore']) > tb.uint(receipt['blue'])
                and tb.uint(header['daaScore']) >= tb.uint(receipt['daa']),
                'stale or multi-parent template requires a new observation')
        rows = tpl['block']['transactions']
        require(rows and rows[0]['subnetworkId'] == '01'+'00'*19, 'missing coinbase')
        for tx in rows[1:]:
            if tx['subnetworkId'] == '4b'+'00'*19:
                packet = bytes.fromhex(tx['payload'])
                if packet.startswith(b'TB1JRD02'):
                    require(len(packet) == 72 and packet[8:] != assignment, 'repeated or malformed joint Ready')


def review_removed_joint(selected, virtual_daa, original_block, transaction_id, source, observations):
    """Reconcile a removed joint block with the virtual UTXO view on four pinned private peers.

    Caller pins peer identity, network and tips around the RPC reads. Neither
    loss of a receipt nor a returned input releases a signed reservation.
    """
    import json
    from smol_admission_carriers import point

    require(len(observations) == 4 and all(any(tb.digest(x, 64)) for x in (selected, original_block, transaction_id))
            and selected != original_block, 'expected a removed joint block and four observations')
    inputs = [point(source), point(dict(transactionId=transaction_id, index=0))]
    results = []
    for sample in observations:
        receipt, assets, changes = sample['receipt'], sample['assets'], sample['changes']
        parents = sorted(sample['parents'])
        require(selected in parents and len(set(parents)) == len(parents) and parents == sorted(sample['nextParents'])
                and receipt['available'] is True and receipt['found'] is False
                and json.loads(receipt['viewJson']) == dict(jointReady=None, point=selected)
                and original_block in changes['removedChainBlockHashes'] and selected in changes['addedChainBlockHashes']
                and assets['available'] is True and assets['sink'] == selected and assets['virtualDaa'] == virtual_daa,
                'different joint removal or virtual state')
        coins = assets['outpoints']
        require([c['outpoint'] for c in coins] == inputs and all(type(c['present']) is bool for c in coins),
                'wrong payment or change lookup')
        # A count alone cannot distinguish acceptance on another branch or
        # a truncated RPC response from the pinned replacement chain.
        added = changes['addedChainBlockHashes']
        removed = changes['removedChainBlockHashes']
        acceptance = changes['acceptedTransactionIds']
        require(added[-1] == selected and removed[0] == original_block
                and len(set(added + removed)) == len(added) + len(removed)
                and [row['acceptingBlockHash'] for row in acceptance] == added,
                'incomplete or mismatched joint payment history')
        accepted = sum(r['acceptedTransactionIds'].count(transaction_id) for r in acceptance)
        require(not accepted or not coins[0]['present'], 'accepted payment still has an unspent input')
        require(accepted <= 1 and not all(c['present'] for c in coins), 'ambiguous joint payment')
        results.append((parents, accepted, coins, changes))
    require(results.count(results[0]) == 4, 'different peer views of the removed payment')
    parents, accepted, coins, _ = results[0]
    return dict(selected=selected, parents=parents, matchingPeers=4, jointReceipt=False, acceptedCount=accepted,
                inputPresent=coins[0]['present'], changePresent=coins[1]['present'], resendAuthorized=False,
                phase='PaymentWithoutJointReceipt' if accepted or coins[1]['present'] else 'AcceptanceUnknown')


def inspect_first_split_joint(installed, generation, proposal, transaction, plans, selected_rows, parent_blue, virtual_daa, *, continuations=None):
    """Check the first fresh v4 joint payment against previously verified signed plans.

    The caller pins the index, checks native readiness and excludes other pending
    spends. Only original shared roots are expected before the first joint payment.
    Existing retries must be checked against their original reservation separately.
    """
    require(tb.uint(generation['generation']) == 1, 'expected initial generation')
    return _inspect_split_joint(installed, generation, proposal, transaction, plans, selected_rows, parent_blue, virtual_daa,
                                continuations=continuations)


def inspect_successor_split_joint(manifest, installed, generation, history, transaction, plans, selected_rows,
                                  parent_blue, virtual_daa):
    """Use the accepted successor roster and schedule with unspent shared roots only.

    The caller checks the original signed plans and the absence of earlier joint
    payments on the pinned branch. Reorg retries require separate reconciliation.
    """
    proposal = successor_proposal(manifest, installed, generation, history)
    return _inspect_split_joint(installed, generation, proposal, transaction, plans, selected_rows, parent_blue, virtual_daa)


def _inspect_split_joint(installed, generation, proposal, transaction, plans, selected_rows, parent_blue, virtual_daa, *, continuations=None):
    assignment = generation['assignment']
    require(installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['build']['privateIntegrationConfig'] is True and installed['shortCourtProfile'] is False
            and installed['tb1Generation']['rules']['genesis'] == installed['genesis']
            and tb.uint(generation['keysRegistered']) == 4
            and generation['stage'] == 'AwaitingRoleFreeze' and any(tb.digest(assignment, 64))
            and transaction['subnetworkId'] == '4b'+'00'*19
            and transaction['payload'] == b'TB1JRD02'.hex()+assignment
            and len(transaction['inputs']) == len(transaction['outputs']) == 1, 'wrong private joint packet')
    rounds = [proposal['rounds'][p] for p in ('EXEC', 'PANEL')]
    elapsed = tb.uint(parent_blue)-max(tb.uint(r['vssAndFreezeBlue'][4]) for r in rounds)
    require(elapsed >= 0 and parent_blue+1 < tb.uint(rounds[0]['vssAndFreezeBlue'][5])
            and tb.uint(virtual_daa) < min(tb.uint(r['releaseFromDaa']) for r in rounds),
            'outside joint payment window')
    seats = proposal['seats']
    require(len(seats) == len({tb.uint(s['index']) for s in seats}) == 4
            and all(s['transactionId'] == installed['premineTxid'] and s['index'] < 8 for s in seats),
            'unexpected joint roster')
    # Mirror funding/role/joint_payer.rs. Only a verified continuation
    # fixes one sponsor across retries. Legacy sponsorship rotates by Blue.
    seat = elapsed % 4 if continuations is None else (tb.uint(generation['generation']) - 1) % 4
    bond = seats[seat]['index']
    plan, terms = plans[bond]
    row = plan['entries']
    require(len(row) == 1 and row[0]['packet'] == 'isolated-role-split-v4.packet'
            and row[0]['outpoint'] == 'ordinary-policy' and terms['version'] == 1
            and terms['genesis'] == plan['genesis'] == installed['genesis']
            and terms['consensus_params'] == installed['consensusParamsId']
            and terms['consensus_schedule'] == installed['consensusScheduleId']
            and terms['payer'] == terms['change_recipient'] and terms['service_income'] is None
            and tb.uint(terms['not_before_daa']) <= virtual_daa < tb.uint(terms['expires_daa']),
            'wrong split authority')
    roots = terms['authorized_sources']
    require(2 <= len(roots) <= 64, 'invalid split width')
    txid = roots[0]['transactionId']
    source = transaction['inputs'][0]['previousOutpoint']
    slot = tb.uint(source['index'], 32)
    require(any(tb.digest(txid, 64)) and txid != installed['premineTxid']
            and roots == [dict(transactionId=txid, index=i) for i in range(len(roots))]
            and 0 < slot < len(roots) and source == roots[slot], 'not the scheduled shared input')
    if continuations is not None:
        from testnet12_tb1_continuous_audit import check_lane
        grant = continuations[bond]
        require(grant['genesis'] == installed['genesis'] and grant['payer'] == terms['payer']
                and tb.uint(grant['not_before_daa']) <= virtual_daa < tb.uint(grant['expires_daa']),
                'wrong joint continuation')
        check_lane(b'TB1JRD02', slot, len(roots))
    matches = [r['utxoEntry'] for r in selected_rows if r['outpoint'] == source]
    require(len(matches) == 1, 'missing or duplicate shared input')
    coin, output = matches[0], transaction['outputs'][0]
    fee = tb.uint(coin['amount'])-tb.uint(output['value'])
    require(coin['isCoinbase'] is False and 0 < tb.uint(coin['blockDaaScore']) <= virtual_daa
            and output['scriptPublicKey'] == coin['scriptPublicKey'] == '000076c440'+terms['payer']+'88a6'
            and output['value'] > 0 and 0 < fee <= min(tb.uint(plan['maximum_fee_sompi']),
                                                      tb.uint(terms['maximum_fee_per_action_sompi'])),
            'wrong shared input or change')
    return dict(bond=bond, seat=seat, source=source, feeSompi=fee, changeSompi=output['value'])


def successor_proposal(manifest, installed, generation, history):
    """Reconstruct the schedule from selected v4 private records, never from the initial proposal.

    The node validates signatures. Callers must pin the records to the selected
    branch. observe_successor does this again on all four peers.
    """
    from hashlib import blake2b, sha256
    from testnet12_tb1_isolated_holders import roster

    previous = history['predecessor']
    next_duty = previous['successor']
    require(installed['network'] == 'devnet-1' and installed['genesis'] != tb.GENESIS
            and installed['build']['privateIntegrationConfig'] is True and installed['shortCourtProfile'] is False
            and sha256(manifest).hexdigest() == installed['manifestSha256']
            and 1 <= tb.uint(previous['generation'])
            and tb.uint(generation['generation']) == previous['generation'] + 1
            and tb.uint(next_duty['keysRegistered']) == tb.uint(generation['keysRegistered']) == 4
            and generation['assignment'] == next_duty['assignment']
            and previous['stage'] == 'WaitingForService', 'different successor or private profile')
    assignment = tb.digest(generation['assignment'], 64)
    prior = tb.digest(previous['assignment'], 64)
    require(any(assignment) and any(prior) and prior != assignment
            and any(tb.digest(generation['authority'], 64)), 'invalid successor identity')

    def role(identity):
        return sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+identity+struct.pack('<Q', 2)).digest()

    records = history['records']
    require(len(records) == 6 and len({r['txid'] for r in records}) == 6
            and len({r['selectedBlock'] for r in records}) == 6
            and all(any(tb.digest(r[k], 64)) for r in records for k in ('txid', 'selectedBlock'))
            and all(tb.uint(a['blue']) < tb.uint(b['blue']) and tb.uint(a['daa']) <= tb.uint(b['daa'])
                    for a, b in zip(records, records[1:]))
            and records[-1]['selectedBlock'] == generation['startBlock']
            and records[-2]['daa'] < tb.uint(previous['roleDeadlineExclusiveDaa']) <= records[-1]['daa']
            and tb.uint(next_duty['serviceFromDaa']) <= records[-1]['daa'] < tb.uint(next_duty['serviceUntilExclusive']),
            'wrong selected handover history or deadline')
    cert, start = (bytes.fromhex(r['payload']) for r in records[-2:])
    opening = start[72:]
    require(len(cert) == 408+3*4628 and cert[:8] == b'TB1HCR01' and cert[8:408] == opening
            and len(opening) == 400 and start[:8] == b'TB1CHO01'
            and start[8:72] == role(prior) and previous['roleRound'] == role(prior).hex()
            and generation['roleRound'] == role(assignment).hex()
            and sha3_512(b'MISAKA/TB1/common-role/rolling-schedule/v1'+opening).hexdigest() == next_duty['derivedSchedule'],
            'different predecessor certificate or schedule')
    network = blake2b(struct.pack('<Q', 8)+b'devnet-1'+tb.digest(installed['genesis'], 64),
                      key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    seats = {}
    for record in records[:4]:
        raw = bytes.fromhex(record['payload'])
        require(len(raw) == 33964 and raw[:8] == b'TB1KEY02' and raw[8:72] == network and raw[72:136] == assignment
                and raw[200:264].hex() == installed['premineTxid'] and raw[268] < 4 and raw[268] not in seats,
                'different key binding or duplicate seat')
        seats[raw[268]] = dict(operator=raw[136:200].hex(), transactionId=raw[200:264].hex(),
                               index=struct.unpack_from('<I', raw, 264)[0])
    ordered = [seats[i] for i in range(4)]
    expected, _ = roster(manifest, installed, {s['index']: None for s in ordered})
    require(sorted(ordered, key=lambda s: s['operator']) == expected, 'selected operator differs from genesis bond')
    rounds = {}
    for i, purpose in enumerate(PURPOSES):
        scores = struct.unpack_from('<8Q', opening, i*128)
        require(all(a < b for a, b in zip(scores[:5], scores[1:6]))
                and records[-1]['blue'] + 2 <= scores[0] and records[-1]['daa'] < scores[6] < scores[7],
                'invalid successor phase or service start')
        rounds[purpose] = dict(vssAndFreezeBlue=list(scores[:6]), releaseFromDaa=scores[6],
                               deadlineExclusiveDaa=scores[7], freezePolicy=opening[i*128+64:i*128+128].hex())
    require(rounds['ROLE']['deadlineExclusiveDaa'] == generation['roleDeadlineExclusiveDaa'], 'ROLE deadline mismatch')
    return dict(seats=ordered, rounds=rounds)


def inspect_successor(manifest, installed, generation, history, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap):
    proposal = successor_proposal(manifest, installed, generation, history)
    return _inspect(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap)


def observe_successor(peers, manifest, installed, generation, history, purpose, joint_txid=None):
    return _observe(peers, manifest, installed, generation, None, purpose, joint_txid, history=history)
